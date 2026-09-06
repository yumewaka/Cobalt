//! The timed notifications of a calendar (SSR only).
//!
//! `design/08_notification.md` §7 sets out the rules precisely, and three of
//! them shape this module:
//!
//! - each occurrence raises `event_reminder` and `event_start` **once**, which
//!   is why the mark is stored rather than kept in memory — a restart must not
//!   send the same reminder again;
//! - a server that was down through a start time does **not** catch up. A
//!   reminder that arrives after the meeting began is worse than none;
//! - a rescheduled occurrence is evaluated afresh, so moving an event clears
//!   what was already raised for it.

use chrono::{DateTime, Duration, Utc};
use cobalt_core::ids::UserId;
use cobalt_core::models::notification::{NotificationCategory, NotificationSource};
use cobalt_core::models::schedule::Event;
use cobalt_core::recurrence::next_occurrence;
use cobalt_db::{Db, NewNotification};
use tracing::warn;

/// How far ahead the reminder is sent (`design/screen_schedule.md` §7).
pub const REMINDER_LEAD: Duration = Duration::minutes(10);

/// How far ahead the job looks for the next occurrence
/// (`design/09_runtime_spec.md` §5.1).
const HORIZON: Duration = Duration::hours(24);

/// How late a crossing may be noticed and still count.
///
/// The job runs every minute, so a boundary crossed within the last minute is
/// current. Anything older was missed while the server was down, and §7 says
/// not to send it.
const GRACE: Duration = Duration::minutes(1);

/// Evaluate every active event and raise what has just come due.
///
/// Returns how many notifications were raised, which the caller logs.
pub async fn tick(db: &Db, now: DateTime<Utc>) -> usize {
    let events = match db.all_active_events().await {
        Ok(events) => events,
        Err(error) => {
            warn!(%error, "予定を取得できませんでした");
            return 0;
        }
    };

    let mut raised = 0;
    for event in events {
        let exceptions = match db.exceptions_of(&event.id).await {
            Ok(exceptions) => exceptions,
            Err(error) => {
                warn!(%error, "予定の例外を取得できませんでした");
                continue;
            }
        };
        // Look back a little as well as forward: an occurrence that started
        // seconds ago is the one whose start notification is due now.
        let Some(occurrence) = next_occurrence(&event, &exceptions, now - GRACE, now + HORIZON)
        else {
            continue;
        };
        let start = occurrence.period.start_at;

        if crossed(now, start - REMINDER_LEAD) {
            raised += raise(db, &event, start, Due::Reminder).await;
        }
        if crossed(now, start) {
            raised += raise(db, &event, start, Due::Start).await;
        }
    }
    raised
}

/// Which of the two timed notices is due.
#[derive(Debug, Clone, Copy)]
enum Due {
    Reminder,
    Start,
}

/// Whether `moment` fell within the minute just gone.
///
/// The one-sided window is what keeps a restart from replaying the past: a
/// moment older than the grace period is simply missed, as §7 requires.
fn crossed(now: DateTime<Utc>, moment: DateTime<Utc>) -> bool {
    moment <= now && now - moment < GRACE
}

/// Raise one notice for one occurrence, unless it was raised before.
async fn raise(db: &Db, event: &Event, start: DateTime<Utc>, due: Due) -> usize {
    // Keyed by the occurrence, not the event: a weekly meeting is reminded
    // about every week.
    let source = occurrence_key(event, start);
    let category = match due {
        Due::Reminder => NotificationCategory::EventReminder,
        Due::Start => NotificationCategory::EventStart,
    };

    match db.notification_exists(category, &source).await {
        Ok(true) => return 0,
        Ok(false) => {}
        Err(error) => {
            warn!(%error, "通知の重複を確認できませんでした");
            return 0;
        }
    }

    let recipients = audience(db, event).await;
    if recipients.is_empty() {
        return 0;
    }

    let when = start.format("%H:%M");
    let summary = match due {
        Due::Reminder => format!("まもなく「{}」が始まります（{when}）", event.title),
        Due::Start => format!("「{}」の開始時刻です", event.title),
    };

    match db
        .notify(
            &recipients,
            &NewNotification {
                category,
                source_kind: NotificationSource::Event,
                source: &source,
                // Raised by the clock, not by a person.
                actor: None,
                summary: &summary,
            },
        )
        .await
    {
        Ok(count) => count,
        Err(error) => {
            warn!(%error, "予定の通知を作成できませんでした");
            0
        }
    }
}

/// Who hears about an occurrence: the organizer and everyone invited
/// (`design/08_notification.md` §1, rows 6 and 7).
async fn audience(db: &Db, event: &Event) -> Vec<UserId> {
    let mut found = vec![event.organizer.clone()];
    for participant in &event.participants {
        let Ok(users) = db.expand_principal(participant).await else {
            continue;
        };
        for user in users {
            if !found.contains(&user) {
                found.push(user);
            }
        }
    }
    found
}

/// The key that identifies one occurrence for the purpose of «raised already».
pub fn occurrence_key(event: &Event, start: DateTime<Utc>) -> String {
    format!("{}#{}", event.id.as_str(), start.to_rfc3339())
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
    fn a_moment_just_gone_counts_as_crossed() {
        let now = at("2026-08-10T10:00:30Z");
        assert!(crossed(now, at("2026-08-10T10:00:00Z")), "30秒前は今の分");
        assert!(crossed(now, at("2026-08-10T10:00:30Z")), "ちょうど今も");
    }

    #[test]
    fn a_moment_still_ahead_has_not_been_crossed() {
        let now = at("2026-08-10T10:00:00Z");
        assert!(!crossed(now, at("2026-08-10T10:00:01Z")));
    }

    #[test]
    fn a_moment_long_past_is_not_replayed() {
        // 停止していて跨いだ分は、起動後にまとめて送らない（§7）。
        let now = at("2026-08-10T12:00:00Z");
        assert!(!crossed(now, at("2026-08-10T10:00:00Z")));
        assert!(!crossed(now, at("2026-08-10T11:58:00Z")));
    }
}
