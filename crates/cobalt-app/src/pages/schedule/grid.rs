//! Laying blocks out on the calendar grid (C-09-03).
//!
//! Pure arithmetic on times, kept apart from the drawing so the awkward parts
//! — an event that spans midnight, two that overlap — are settled by tests
//! rather than by looking at the screen.

use chrono::{DateTime, Datelike, Duration, Timelike, Utc};

/// First hour the day grid shows.
pub const DAY_START_HOUR: u32 = 0;

/// Where one block sits within a day column, as fractions of the day.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Placement {
    /// Distance from the top, 0.0 at midnight and 1.0 at the next midnight.
    pub top: f32,
    /// Height as a fraction of the day.
    pub height: f32,
}

/// Where a block sits on `day`, clipped to that day.
///
/// An event running past midnight appears on both days, each time clipped —
/// which is what a calendar shows, rather than one block overflowing its
/// column.
pub fn place_on(
    day: DateTime<Utc>,
    start_at: DateTime<Utc>,
    end_at: DateTime<Utc>,
) -> Option<Placement> {
    let day_start = day
        .with_hour(DAY_START_HOUR)?
        .with_minute(0)?
        .with_second(0)?
        .with_nanosecond(0)?;
    let day_end = day_start + Duration::days(1);

    if end_at <= day_start || start_at >= day_end {
        return None;
    }
    let from = start_at.max(day_start);
    let to = end_at.min(day_end);

    let span = (day_end - day_start).num_seconds() as f32;
    let top = (from - day_start).num_seconds() as f32 / span;
    let height = (to - from).num_seconds() as f32 / span;
    Some(Placement {
        top,
        // A very short event still needs to be clickable.
        height: height.max(0.01),
    })
}

/// How finely a click or a drag lands on the clock.
///
/// Fifteen minutes is the smallest step the day grid can be aimed at by hand,
/// and it keeps a dropped block on a time somebody would have typed.
pub const SNAP_MINUTES: i64 = 15;

/// The time a point in a day column stands for (E-09-01, E-09-04).
///
/// `fraction` is how far down the column the pointer is, 0.0 at its top and
/// 1.0 at its bottom. The result is snapped and clamped to the day, so a drop
/// on the very bottom edge does not roll over into tomorrow.
pub fn time_at(day: DateTime<Utc>, fraction: f32) -> DateTime<Utc> {
    let day_start = day
        .with_hour(DAY_START_HOUR)
        .and_then(|at| at.with_minute(0))
        .and_then(|at| at.with_second(0))
        .and_then(|at| at.with_nanosecond(0))
        .unwrap_or(day);
    let minutes = (f64::from(fraction.clamp(0.0, 1.0)) * 24.0 * 60.0) as i64;
    let snapped = (minutes / SNAP_MINUTES) * SNAP_MINUTES;
    day_start + Duration::minutes(snapped.min(24 * 60 - SNAP_MINUTES))
}

/// Whether two spans share any time — used to warn about a clash (§3, 予定の重複).
pub fn clashes(
    left: (DateTime<Utc>, DateTime<Utc>),
    right: (DateTime<Utc>, DateTime<Utc>),
) -> bool {
    left.0 < right.1 && right.0 < left.1
}

/// The days a view covers, one column each.
pub fn days_between(from: DateTime<Utc>, to: DateTime<Utc>) -> Vec<DateTime<Utc>> {
    let mut days = Vec::new();
    let mut cursor = from;
    while cursor < to && days.len() < 42 {
        days.push(cursor);
        cursor += Duration::days(1);
    }
    days
}

/// The heading of one column: 「月3」.
pub fn day_label(day: DateTime<Utc>) -> String {
    const NAMES: [&str; 7] = ["月", "火", "水", "木", "金", "土", "日"];
    let name = NAMES[day.weekday().num_days_from_monday() as usize];
    format!("{name}{}", day.day())
}

/// The clock time a block shows: 「10:00」.
pub fn clock(at: DateTime<Utc>) -> String {
    at.format("%H:%M").to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(text: &str) -> DateTime<Utc> {
        DateTime::parse_from_rfc3339(text)
            .expect("timestamp")
            .with_timezone(&Utc)
    }

    #[test]
    fn a_block_sits_where_its_hours_are() {
        let day = at("2026-08-05T00:00:00Z");
        let placed =
            place_on(day, at("2026-08-05T06:00:00Z"), at("2026-08-05T12:00:00Z")).expect("同じ日");
        assert!((placed.top - 0.25).abs() < 0.001, "6時は4分の1");
        assert!((placed.height - 0.25).abs() < 0.001, "6時間は4分の1");
    }

    #[test]
    fn an_event_on_another_day_is_not_placed() {
        let day = at("2026-08-05T00:00:00Z");
        assert!(place_on(day, at("2026-08-06T10:00:00Z"), at("2026-08-06T11:00:00Z")).is_none());
        assert!(place_on(day, at("2026-08-04T10:00:00Z"), at("2026-08-04T11:00:00Z")).is_none());
    }

    #[test]
    fn an_event_across_midnight_is_clipped_to_each_day() {
        let first = at("2026-08-05T00:00:00Z");
        let second = at("2026-08-06T00:00:00Z");
        let start = at("2026-08-05T22:00:00Z");
        let end = at("2026-08-06T02:00:00Z");

        let evening = place_on(first, start, end).expect("初日");
        assert!((evening.top - 22.0 / 24.0).abs() < 0.001);
        assert!(
            (evening.height - 2.0 / 24.0).abs() < 0.001,
            "初日は22時から24時まで"
        );

        let morning = place_on(second, start, end).expect("翌日");
        assert!(morning.top.abs() < 0.001, "翌日は0時から");
        assert!((morning.height - 2.0 / 24.0).abs() < 0.001);
    }

    #[test]
    fn a_very_short_event_is_still_visible() {
        let day = at("2026-08-05T00:00:00Z");
        let placed =
            place_on(day, at("2026-08-05T10:00:00Z"), at("2026-08-05T10:01:00Z")).expect("同じ日");
        assert!(placed.height >= 0.01, "潰れて押せなくならない");
    }

    #[test]
    fn a_clash_is_noticed_but_touching_ends_are_not() {
        let morning = (at("2026-08-05T10:00:00Z"), at("2026-08-05T11:00:00Z"));
        let overlapping = (at("2026-08-05T10:30:00Z"), at("2026-08-05T11:30:00Z"));
        let adjacent = (at("2026-08-05T11:00:00Z"), at("2026-08-05T12:00:00Z"));
        assert!(clashes(morning, overlapping));
        assert!(!clashes(morning, adjacent), "続けての予定は重複ではない");
    }

    #[test]
    fn a_week_has_seven_columns_named_by_weekday() {
        let days = days_between(at("2026-08-03T00:00:00Z"), at("2026-08-10T00:00:00Z"));
        assert_eq!(days.len(), 7);
        assert_eq!(day_label(days[0]), "月3");
        assert_eq!(day_label(days[6]), "日9");
    }

    #[test]
    fn a_point_in_the_column_becomes_a_quarter_hour() {
        let day = at("2026-08-05T00:00:00Z");
        assert_eq!(time_at(day, 0.0), at("2026-08-05T00:00:00Z"));
        assert_eq!(time_at(day, 0.5), at("2026-08-05T12:00:00Z"));
        // 10時7分ぶんの位置は10時に丸める。
        assert_eq!(time_at(day, 10.12 / 24.0), at("2026-08-05T10:00:00Z"));
    }

    #[test]
    fn a_point_at_the_very_bottom_stays_on_the_same_day() {
        let day = at("2026-08-05T00:00:00Z");
        assert_eq!(time_at(day, 1.0), at("2026-08-05T23:45:00Z"));
        assert_eq!(time_at(day, 4.2), at("2026-08-05T23:45:00Z"), "枠の外でも");
    }
}
