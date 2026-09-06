//! Working out when a repeating event actually falls
//! (`design/09_runtime_spec.md` §5.1–§5.2).
//!
//! Occurrences are never stored. A repeating event is one record plus a rule,
//! and the calendar asks for the occurrences that overlap the window it is
//! drawing (confirmed 2026-08-08). That decision is what makes 「無期限」
//! workable: an endless rule is only ever expanded across a window someone is
//! looking at.
//!
//! Everything here is a pure function of the rule and the window, so the
//! awkward cases — a monthly event on the 31st, an exception that moves one
//! occurrence — are settled by tests rather than by inspection.

use chrono::{DateTime, Datelike, Duration, TimeZone, Utc};

use crate::models::common::{
    RecurrenceEnd, RecurrenceFrequency, RecurrenceRule, TimeRange, Weekday,
};
use crate::models::schedule::{Event, EventException, EventOverride, ExceptionKind};

/// Most occurrences one expansion will produce.
///
/// `design/09_runtime_spec.md` §12.4 left the bound to the build phase. A
/// window is at most a month of calendar and the finest rule is daily, so a
/// few hundred covers every honest case; the cap is what stops a rule with a
/// one-minute interval — which nothing in the UI can produce, but a crafted
/// request could — from spinning.
pub const MAX_OCCURRENCES: usize = 500;

/// One dated instance of an event, after the exceptions have been applied.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Occurrence {
    /// The start the rule produced, which identifies the occurrence even when
    /// an exception has moved it. This is what an exception is keyed by, so it
    /// must be the original and not the overridden time.
    pub occurrence_start: DateTime<Utc>,
    /// When it actually runs, after any override.
    pub period: TimeRange,
    pub title: String,
    pub location: Option<String>,
    pub note: Option<String>,
    /// Whether an exception changed this one.
    pub modified: bool,
}

/// The occurrences of `event` that overlap `window`, exceptions applied.
///
/// A one-off event yields itself when it overlaps. A cancelled occurrence
/// yields nothing.
pub fn occurrences_in(
    event: &Event,
    exceptions: &[EventException],
    window: TimeRange,
) -> Vec<Occurrence> {
    let Some(rule) = &event.recurrence else {
        // A single event is just an occurrence that happens to be alone.
        return if overlaps(&event.period, &window) {
            vec![Occurrence {
                occurrence_start: event.period.start_at,
                period: event.period.clone(),
                title: event.title.clone(),
                location: event.location.clone(),
                note: event.note.clone(),
                modified: false,
            }]
        } else {
            Vec::new()
        };
    };

    let length = event.period.end_at - event.period.start_at;
    let mut found = Vec::new();
    for start in starts_of(rule, event.period.start_at, &window) {
        let period = TimeRange {
            start_at: start,
            end_at: start + length,
            all_day: event.period.all_day,
        };
        // An occurrence the rule produces outside the window is skipped only
        // after the exceptions are applied: a moved occurrence may have been
        // dragged into the window from outside it.
        let Some(occurrence) = apply_exceptions(event, exceptions, start, period) else {
            continue;
        };
        if overlaps(&occurrence.period, &window) {
            found.push(occurrence);
        }
    }
    found
}

/// The next occurrence at or after `from`, looking no further than `horizon`.
///
/// The reminder job asks this rather than expanding a window
/// (`design/09_runtime_spec.md` §5.1: 通知の判定は24時間先まで).
pub fn next_occurrence(
    event: &Event,
    exceptions: &[EventException],
    from: DateTime<Utc>,
    horizon: DateTime<Utc>,
) -> Option<Occurrence> {
    let window = TimeRange {
        start_at: from,
        end_at: horizon,
        all_day: false,
    };
    occurrences_in(event, exceptions, window)
        .into_iter()
        .filter(|occurrence| occurrence.period.start_at >= from)
        .min_by_key(|occurrence| occurrence.period.start_at)
}

/// Apply the exception recorded for one occurrence, if there is one.
///
/// Returns `None` when the occurrence was cancelled.
fn apply_exceptions(
    event: &Event,
    exceptions: &[EventException],
    occurrence_start: DateTime<Utc>,
    period: TimeRange,
) -> Option<Occurrence> {
    let held = exceptions
        .iter()
        .find(|exception| exception.occurrence_start == occurrence_start);

    let mut occurrence = Occurrence {
        occurrence_start,
        period,
        title: event.title.clone(),
        location: event.location.clone(),
        note: event.note.clone(),
        modified: false,
    };

    let Some(exception) = held else {
        return Some(occurrence);
    };
    if exception.kind == ExceptionKind::Cancelled {
        return None;
    }
    if let Some(over) = &exception.override_values {
        overlay(&mut occurrence, over);
    }
    occurrence.modified = true;
    Some(occurrence)
}

/// Put the overridden fields on top of the occurrence.
fn overlay(occurrence: &mut Occurrence, over: &EventOverride) {
    if let Some(period) = &over.period {
        occurrence.period = period.clone();
    }
    if let Some(title) = &over.title {
        occurrence.title = title.clone();
    }
    if over.location.is_some() {
        occurrence.location = over.location.clone();
    }
    if over.note.is_some() {
        occurrence.note = over.note.clone();
    }
}

/// The start times the rule produces that could touch the window.
///
/// Walking from the first occurrence rather than jumping to the window keeps
/// the count-limited and monthly cases honest: 「5回だけ」 means the fifth from
/// the beginning, not the fifth from wherever the calendar happens to be.
fn starts_of(
    rule: &RecurrenceRule,
    first: DateTime<Utc>,
    window: &TimeRange,
) -> Vec<DateTime<Utc>> {
    let interval = rule.interval.max(1);
    let mut produced = 0_u32;
    let mut found = Vec::new();
    let mut step = 0_u32;

    loop {
        if found.len() >= MAX_OCCURRENCES || step > u32::MAX / 2 {
            break;
        }
        // Where this step sits on the calendar, whether or not it yields an
        // occurrence. A monthly rule on the 31st produces nothing in February,
        // and that is a gap in the series — not its end — so the walk needs a
        // marker that exists at every step.
        let Some(anchor) = anchor_of(rule, first, interval, step) else {
            break;
        };
        let candidates = starts_at_step(rule, first, interval, step);
        step += 1;

        for start in candidates {
            if start < first {
                continue;
            }
            // 回数指定は、窓の内外にかかわらず先頭から数える。
            if rule.end_kind == RecurrenceEnd::Count {
                if produced >= rule.count.unwrap_or(0) {
                    return found;
                }
                produced += 1;
            }
            if rule.end_kind == RecurrenceEnd::Until {
                if let Some(until) = rule.until {
                    if start > until {
                        return found;
                    }
                }
            }
            // The window's own start is not a floor: an occurrence beginning
            // before it may still run into it, so anything up to a day earlier
            // is kept and filtered later by the overlap test.
            if start >= window.start_at - Duration::days(1) && start < window.end_at {
                found.push(start);
            }
        }

        // Past the window, with nothing left that could come back into it.
        if anchor >= window.end_at {
            break;
        }
    }
    found
}

/// Where one step of the rule lands, whether or not it yields an occurrence.
///
/// Used only to decide when the walk has gone past the window, which is why it
/// picks a date that always exists — the first of the month rather than the
/// 31st.
fn anchor_of(
    rule: &RecurrenceRule,
    first: DateTime<Utc>,
    interval: u32,
    step: u32,
) -> Option<DateTime<Utc>> {
    let advance = i64::from(interval) * i64::from(step);
    match rule.frequency {
        RecurrenceFrequency::Daily => first.checked_add_signed(Duration::days(advance)),
        RecurrenceFrequency::Weekly => first.checked_add_signed(Duration::weeks(advance)),
        RecurrenceFrequency::Monthly => {
            let (year, month) = advance_month(first.year(), first.month(), advance)?;
            same_time_on(first, year, month, 1)
        }
        RecurrenceFrequency::Yearly => {
            let year = first.year().checked_add(i32::try_from(advance).ok()?)?;
            same_time_on(first, year, 1, 1)
        }
    }
}

/// The start times produced at one step of the rule.
///
/// Empty when the step falls on a date that does not exist — 31 February and
/// the like. That is a gap in the series rather than its end, so the caller
/// skips it and carries on.
fn starts_at_step(
    rule: &RecurrenceRule,
    first: DateTime<Utc>,
    interval: u32,
    step: u32,
) -> Vec<DateTime<Utc>> {
    let advance = i64::from(interval) * i64::from(step);
    match rule.frequency {
        RecurrenceFrequency::Daily => vec![first + Duration::days(advance)],
        RecurrenceFrequency::Weekly => {
            let week = first + Duration::weeks(advance);
            if rule.by_weekday.is_empty() {
                return vec![week];
            }
            // 曜日指定があるときは、その週の該当曜日すべてが回になる。
            let monday = week - Duration::days(i64::from(week.weekday().num_days_from_monday()));
            let mut starts: Vec<DateTime<Utc>> = rule
                .by_weekday
                .iter()
                .map(|day| monday + Duration::days(i64::from(offset_of(*day))))
                .collect();
            starts.sort();
            starts
        }
        RecurrenceFrequency::Monthly => {
            let day = rule.by_monthday.unwrap_or_else(|| first.day());
            let Some((year, month)) = advance_month(first.year(), first.month(), advance) else {
                return Vec::new();
            };
            // 31日指定の月に31日が無ければ、その月は回が無い（前後にずらさない）。
            same_time_on(first, year, month, day)
                .map(|start| vec![start])
                .unwrap_or_default()
        }
        RecurrenceFrequency::Yearly => {
            let Some(year) = i32::try_from(advance)
                .ok()
                .and_then(|years| first.year().checked_add(years))
            else {
                return Vec::new();
            };
            // 2月29日の年次は、閏年でない年には回が無い。
            same_time_on(first, year, first.month(), first.day())
                .map(|start| vec![start])
                .unwrap_or_default()
        }
    }
}

/// Move `months` on from a year and month.
fn advance_month(year: i32, month: u32, months: i64) -> Option<(i32, u32)> {
    let total = i64::from(year) * 12 + i64::from(month) - 1 + months;
    let year = i32::try_from(total.div_euclid(12)).ok()?;
    let month = u32::try_from(total.rem_euclid(12)).ok()? + 1;
    Some((year, month))
}

/// The same clock time on another date, or `None` when that date does not
/// exist (31 February, for instance).
fn same_time_on(like: DateTime<Utc>, year: i32, month: u32, day: u32) -> Option<DateTime<Utc>> {
    Utc.with_ymd_and_hms(year, month, day, like.hour(), like.minute(), like.second())
        .single()
}

/// Days from Monday.
fn offset_of(day: Weekday) -> u32 {
    match day {
        Weekday::Monday => 0,
        Weekday::Tuesday => 1,
        Weekday::Wednesday => 2,
        Weekday::Thursday => 3,
        Weekday::Friday => 4,
        Weekday::Saturday => 5,
        Weekday::Sunday => 6,
    }
}

/// Whether two spans share any time.
///
/// Touching ends do not overlap: a meeting ending at 11:00 and one starting at
/// 11:00 are not simultaneous.
pub fn overlaps(left: &TimeRange, right: &TimeRange) -> bool {
    left.start_at < right.end_at && right.start_at < left.end_at
}

use chrono::Timelike;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ids::{EventExceptionId, EventId, OrganizationId, UserId};
    use crate::models::common::{ActorRef, Meta};
    use crate::models::schedule::EventVisibility;

    fn at(text: &str) -> DateTime<Utc> {
        DateTime::parse_from_rfc3339(text)
            .expect("timestamp")
            .with_timezone(&Utc)
    }

    fn window(from: &str, to: &str) -> TimeRange {
        TimeRange {
            start_at: at(from),
            end_at: at(to),
            all_day: false,
        }
    }

    fn event(period: TimeRange, recurrence: Option<RecurrenceRule>) -> Event {
        Event {
            id: EventId::generate(),
            organizer: UserId::generate(),
            organization: OrganizationId::generate(),
            title: "定例会議".into(),
            period,
            location: Some("第1会議室".into()),
            note: None,
            visibility: EventVisibility::Title,
            recurrence,
            participants: Vec::new(),
            notify_by_mail: false,
            meeting: None,
            meta: Meta::created(ActorRef::System, Utc::now()),
        }
    }

    fn weekly(days: Vec<Weekday>, end_kind: RecurrenceEnd) -> RecurrenceRule {
        RecurrenceRule {
            frequency: RecurrenceFrequency::Weekly,
            interval: 1,
            by_weekday: days,
            by_monthday: None,
            end_kind,
            count: None,
            until: None,
        }
    }

    #[test]
    fn a_single_event_appears_only_when_it_overlaps() {
        let held = event(window("2026-08-05T10:00:00Z", "2026-08-05T11:00:00Z"), None);
        let inside = occurrences_in(
            &held,
            &[],
            window("2026-08-03T00:00:00Z", "2026-08-10T00:00:00Z"),
        );
        assert_eq!(inside.len(), 1);
        let outside = occurrences_in(
            &held,
            &[],
            window("2026-09-01T00:00:00Z", "2026-09-08T00:00:00Z"),
        );
        assert!(outside.is_empty());
    }

    #[test]
    fn an_event_running_into_the_window_is_included() {
        // 前日22時から当日1時まで。窓は当日から。
        let held = event(window("2026-08-04T22:00:00Z", "2026-08-05T01:00:00Z"), None);
        let found = occurrences_in(
            &held,
            &[],
            window("2026-08-05T00:00:00Z", "2026-08-06T00:00:00Z"),
        );
        assert_eq!(found.len(), 1, "またいでいる予定も窓に入る");
    }

    #[test]
    fn touching_ends_do_not_overlap() {
        let earlier = window("2026-08-05T10:00:00Z", "2026-08-05T11:00:00Z");
        let later = window("2026-08-05T11:00:00Z", "2026-08-05T12:00:00Z");
        assert!(!overlaps(&earlier, &later));
    }

    #[test]
    fn a_weekly_rule_lands_on_the_named_days() {
        let held = event(
            window("2026-08-03T10:00:00Z", "2026-08-03T11:00:00Z"),
            Some(weekly(
                vec![Weekday::Monday, Weekday::Wednesday],
                RecurrenceEnd::Never,
            )),
        );
        let found = occurrences_in(
            &held,
            &[],
            window("2026-08-03T00:00:00Z", "2026-08-10T00:00:00Z"),
        );
        let days: Vec<u32> = found.iter().map(|o| o.period.start_at.day()).collect();
        assert_eq!(days, vec![3, 5], "月曜と水曜");
    }

    #[test]
    fn an_endless_rule_is_expanded_only_across_the_window() {
        let held = event(
            window("2020-01-01T10:00:00Z", "2020-01-01T11:00:00Z"),
            Some(RecurrenceRule {
                frequency: RecurrenceFrequency::Daily,
                interval: 1,
                by_weekday: Vec::new(),
                by_monthday: None,
                end_kind: RecurrenceEnd::Never,
                count: None,
                until: None,
            }),
        );
        // 6年前から毎日でも、返るのは窓の分だけ。
        let found = occurrences_in(
            &held,
            &[],
            window("2026-08-03T00:00:00Z", "2026-08-10T00:00:00Z"),
        );
        assert_eq!(found.len(), 7);
    }

    #[test]
    fn a_count_limited_rule_counts_from_the_beginning() {
        let held = event(
            window("2026-08-03T10:00:00Z", "2026-08-03T11:00:00Z"),
            Some(RecurrenceRule {
                frequency: RecurrenceFrequency::Weekly,
                interval: 1,
                by_weekday: Vec::new(),
                by_monthday: None,
                end_kind: RecurrenceEnd::Count,
                count: Some(3),
                until: None,
            }),
        );
        // 3回きり＝8/3, 8/10, 8/17。9月の窓には何も無い。
        let august = occurrences_in(
            &held,
            &[],
            window("2026-08-01T00:00:00Z", "2026-09-01T00:00:00Z"),
        );
        assert_eq!(august.len(), 3);
        let september = occurrences_in(
            &held,
            &[],
            window("2026-09-01T00:00:00Z", "2026-10-01T00:00:00Z"),
        );
        assert!(september.is_empty());
    }

    #[test]
    fn an_until_rule_stops_on_its_date() {
        let mut rule = weekly(Vec::new(), RecurrenceEnd::Until);
        rule.until = Some(at("2026-08-17T00:00:00Z"));
        let held = event(
            window("2026-08-03T10:00:00Z", "2026-08-03T11:00:00Z"),
            Some(rule),
        );
        let found = occurrences_in(
            &held,
            &[],
            window("2026-08-01T00:00:00Z", "2026-09-01T00:00:00Z"),
        );
        // 8/3 と 8/10。8/17 は 10:00 で until の 00:00 を過ぎている。
        assert_eq!(found.len(), 2);
    }

    #[test]
    fn a_monthly_rule_skips_the_months_that_lack_the_day() {
        let held = event(
            window("2026-01-31T10:00:00Z", "2026-01-31T11:00:00Z"),
            Some(RecurrenceRule {
                frequency: RecurrenceFrequency::Monthly,
                interval: 1,
                by_weekday: Vec::new(),
                by_monthday: Some(31),
                end_kind: RecurrenceEnd::Never,
                count: None,
                until: None,
            }),
        );
        // 2月に31日は無い。前後にずらさず、その月は回が無い。
        let february = occurrences_in(
            &held,
            &[],
            window("2026-02-01T00:00:00Z", "2026-03-01T00:00:00Z"),
        );
        assert!(february.is_empty(), "2月31日は作らない");
        let march = occurrences_in(
            &held,
            &[],
            window("2026-03-01T00:00:00Z", "2026-04-01T00:00:00Z"),
        );
        assert_eq!(march.len(), 1, "3月31日はある");
    }

    #[test]
    fn a_cancelled_occurrence_disappears() {
        let held = event(
            window("2026-08-03T10:00:00Z", "2026-08-03T11:00:00Z"),
            Some(weekly(Vec::new(), RecurrenceEnd::Never)),
        );
        let exception = EventException {
            id: EventExceptionId::generate(),
            event: held.id.clone(),
            occurrence_start: at("2026-08-10T10:00:00Z"),
            kind: ExceptionKind::Cancelled,
            override_values: None,
            meta: Meta::created(ActorRef::System, Utc::now()),
        };
        let found = occurrences_in(
            &held,
            &[exception],
            window("2026-08-01T00:00:00Z", "2026-08-25T00:00:00Z"),
        );
        let days: Vec<u32> = found.iter().map(|o| o.period.start_at.day()).collect();
        assert_eq!(days, vec![3, 17, 24], "10日だけ消える");
    }

    #[test]
    fn a_modified_occurrence_carries_its_override() {
        let held = event(
            window("2026-08-03T10:00:00Z", "2026-08-03T11:00:00Z"),
            Some(weekly(Vec::new(), RecurrenceEnd::Never)),
        );
        let exception = EventException {
            id: EventExceptionId::generate(),
            event: held.id.clone(),
            occurrence_start: at("2026-08-10T10:00:00Z"),
            kind: ExceptionKind::Modified,
            override_values: Some(EventOverride {
                period: Some(window("2026-08-10T14:00:00Z", "2026-08-10T15:00:00Z")),
                title: Some("臨時会議".into()),
                ..EventOverride::default()
            }),
            meta: Meta::created(ActorRef::System, Utc::now()),
        };
        let found = occurrences_in(
            &held,
            &[exception],
            window("2026-08-10T00:00:00Z", "2026-08-11T00:00:00Z"),
        );
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].title, "臨時会議");
        assert_eq!(found[0].period.start_at, at("2026-08-10T14:00:00Z"));
        // 例外の照合に使う鍵は、動かす前の時刻のまま。
        assert_eq!(found[0].occurrence_start, at("2026-08-10T10:00:00Z"));
        assert!(found[0].modified);
    }

    #[test]
    fn the_next_occurrence_is_what_the_reminder_asks_for() {
        let held = event(
            window("2026-08-03T10:00:00Z", "2026-08-03T11:00:00Z"),
            Some(weekly(Vec::new(), RecurrenceEnd::Never)),
        );
        let next = next_occurrence(
            &held,
            &[],
            at("2026-08-05T00:00:00Z"),
            at("2026-08-12T00:00:00Z"),
        )
        .expect("次の回");
        assert_eq!(next.period.start_at, at("2026-08-10T10:00:00Z"));
    }

    #[test]
    fn an_expansion_is_bounded() {
        // 1分間隔は画面からは作れないが、要求としては来うる。
        let held = event(
            window("2026-08-03T00:00:00Z", "2026-08-03T00:01:00Z"),
            Some(RecurrenceRule {
                frequency: RecurrenceFrequency::Daily,
                interval: 1,
                by_weekday: Vec::new(),
                by_monthday: None,
                end_kind: RecurrenceEnd::Never,
                count: None,
                until: None,
            }),
        );
        // 10年分を要求しても打ち切られる。
        let found = occurrences_in(
            &held,
            &[],
            window("2026-08-03T00:00:00Z", "2036-08-03T00:00:00Z"),
        );
        assert_eq!(found.len(), MAX_OCCURRENCES);
    }
}
