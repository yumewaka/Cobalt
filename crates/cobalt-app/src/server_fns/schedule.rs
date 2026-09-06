//! スケジュール（F-10, screen S-09）.
//!
//! What distinguishes this module from the others is that the *shape* of the
//! answer depends on the permission, not just whether an answer is given. A
//! colleague looking at a private event gets a block with no title field at
//! all — the server never puts one in, so there is nothing for a curious
//! reader of the response to find (`design/08_authz.md` §8.1).
//!
//! Occurrences are computed per request and never stored
//! (`design/09_runtime_spec.md` §5.1), so every read names the window it wants.

use leptos::prelude::*;

use crate::server_fns::views::{AvailabilityRow, CalendarBlock, EventDetail};

/// The blocks to draw for a window (C-09-03).
///
/// `subjects` is the 表示メンバー list; empty means the caller's own calendar.
#[server(GetCalendar, "/api")]
pub async fn get_calendar(
    from: String,
    to: String,
    subjects: String,
) -> Result<Vec<CalendarBlock>, ServerFnError> {
    use crate::server_fns::guard::{require_context, require_session, state};
    use crate::server_fns::support::{parse_id, split_list, to_server_error};
    use cobalt_core::ids::UserId;

    let session = require_session().await?;
    let context = require_context().await?;
    let db = &state().db;

    let window = parse_window(&from, &to)?;
    let mut wanted: Vec<UserId> = Vec::new();
    for raw in split_list(&subjects) {
        wanted.push(parse_id(&raw, UserId::parse)?);
    }
    if wanted.is_empty() {
        wanted.push(session.user.clone());
    }

    let dated = db
        .events_in_window(&context, &wanted, window)
        .await
        .map_err(to_server_error)?;

    let mut blocks = Vec::new();
    for held in dated {
        blocks.push(to_block(db, &context, held).await);
    }
    Ok(blocks)
}

/// One event in full (S-09-2), refused when the viewer may not see it.
#[server(GetEventDetail, "/api")]
pub async fn get_event_detail(
    event_id: String,
    occurrence_start: String,
) -> Result<EventDetail, ServerFnError> {
    use crate::server_fns::guard::{require_context, state};
    use crate::server_fns::support::{parse_id, to_server_error};
    use cobalt_core::authz::{can_modify_event, event_access, EventAccess};
    use cobalt_core::ids::EventId;

    let context = require_context().await?;
    let db = &state().db;
    let id = parse_id(&event_id, EventId::parse)?;
    let event = db
        .require_visible_event(&context, &id)
        .await
        .map_err(to_server_error)?;

    // 「予定あり」しか見えない相手には詳細を返さない。画面も開かないが
    // （E-09-03）、経路そのものを塞いでおく。
    let access = event_access(&context, &event);
    if access == EventAccess::BusyOnly {
        return Err(ServerFnError::new(cobalt_core::messages::FORBIDDEN));
    }
    let full = access == EventAccess::Full;

    // その回に効いている例外を重ねて返す。
    let exceptions = db.exceptions_of(&event.id).await.map_err(to_server_error)?;
    let shown = occurrence_of(&event, &exceptions, &occurrence_start);

    Ok(EventDetail {
        event_id: event.id.as_str().to_string(),
        occurrence_start: shown
            .as_ref()
            .map(|found| found.occurrence_start.to_rfc3339())
            .unwrap_or_default(),
        title: shown
            .as_ref()
            .map_or_else(|| event.title.clone(), |found| found.title.clone()),
        start_at: shown
            .as_ref()
            .map_or(event.period.start_at, |found| found.period.start_at)
            .to_rfc3339(),
        end_at: shown
            .as_ref()
            .map_or(event.period.end_at, |found| found.period.end_at)
            .to_rfc3339(),
        all_day: event.period.all_day,
        location: event.location.clone().unwrap_or_default(),
        // メモと参加者は「表題まで」の相手には見せない（§8.1）。
        note: if full {
            event.note.clone().unwrap_or_default()
        } else {
            String::new()
        },
        visibility: match event.visibility {
            cobalt_core::models::schedule::EventVisibility::Title => "title".to_string(),
            cobalt_core::models::schedule::EventVisibility::Private => "private".to_string(),
        },
        organizer_name: display_name_of(db, &event.organizer).await,
        editable: can_modify_event(&context, &event),
        repeating: event.recurrence.is_some(),
        recurrence: event.recurrence.as_ref().map(to_recurrence_form),
        participants: if full {
            participant_rows(db, &event.participants).await
        } else {
            Vec::new()
        },
        notify_by_mail: event.notify_by_mail,
        meeting_id: event.meeting.as_ref().map(|id| id.as_str().to_string()),
    })
}

/// Create an event (E-09-05).
#[server(CreateEvent, "/api")]
#[allow(clippy::too_many_arguments)]
pub async fn create_event(
    title: String,
    start_at: String,
    end_at: String,
    all_day: bool,
    location: String,
    note: String,
    visibility: String,
    participants: String,
    notify_by_mail: bool,
    recurrence: String,
) -> Result<String, ServerFnError> {
    use crate::server_fns::guard::{require_context, state};
    use crate::server_fns::support::to_server_error;

    let context = require_context().await?;
    let db = &state().db;
    let draft = build_draft(
        title,
        start_at,
        end_at,
        all_day,
        location,
        note,
        visibility,
        participants,
        notify_by_mail,
        recurrence,
    )?;

    let event = db
        .create_event(&context, draft)
        .await
        .map_err(to_server_error)?;
    announce_event(db, &event, EventNotice::Invited).await;
    Ok(event.id.as_str().to_string())
}

/// Change an event, as far as the chosen scope reaches (E-09-10).
#[server(UpdateEvent, "/api")]
#[allow(clippy::too_many_arguments)]
pub async fn update_event(
    event_id: String,
    occurrence_start: String,
    scope: String,
    title: String,
    start_at: String,
    end_at: String,
    all_day: bool,
    location: String,
    note: String,
    visibility: String,
    participants: String,
    notify_by_mail: bool,
    recurrence: String,
) -> Result<String, ServerFnError> {
    use crate::server_fns::guard::{require_context, state};
    use crate::server_fns::support::{parse_id, to_server_error};
    use cobalt_core::ids::EventId;

    let context = require_context().await?;
    let db = &state().db;
    let id = parse_id(&event_id, EventId::parse)?;
    let draft = build_draft(
        title,
        start_at,
        end_at,
        all_day,
        location,
        note,
        visibility,
        participants,
        notify_by_mail,
        recurrence,
    )?;

    let event = db
        .update_event(
            &context,
            &id,
            parse_optional_time(&occurrence_start)?,
            draft,
            parse_scope(&scope)?,
        )
        .await
        .map_err(to_server_error)?;
    announce_event(db, &event, EventNotice::Changed).await;
    Ok(event.id.as_str().to_string())
}

/// Delete an event, as far as the chosen scope reaches (E-09-19).
#[server(DeleteEvent, "/api")]
pub async fn delete_event(
    event_id: String,
    occurrence_start: String,
    scope: String,
) -> Result<(), ServerFnError> {
    use crate::server_fns::guard::{require_context, state};
    use crate::server_fns::support::{parse_id, to_server_error};
    use cobalt_core::ids::EventId;

    let context = require_context().await?;
    let db = &state().db;
    let id = parse_id(&event_id, EventId::parse)?;
    // Read it before it goes, so the participants can still be told.
    let event = db
        .require_own_event(&context, &id)
        .await
        .map_err(to_server_error)?;

    db.delete_event(
        &context,
        &id,
        parse_optional_time(&occurrence_start)?,
        parse_scope(&scope)?,
    )
    .await
    .map_err(to_server_error)?;

    announce_event(db, &event, EventNotice::Cancelled).await;
    Ok(())
}

/// Move or resize an event by dragging it (E-09-04).
///
/// Separate from [`update_event`] because the drag knows only the new times;
/// everything else stays as it was.
#[server(MoveEvent, "/api")]
pub async fn move_event(
    event_id: String,
    occurrence_start: String,
    scope: String,
    start_at: String,
    end_at: String,
) -> Result<(), ServerFnError> {
    use crate::server_fns::guard::{require_context, state};
    use crate::server_fns::support::{parse_id, to_server_error};
    use cobalt_core::ids::EventId;
    use cobalt_db::EventDraft;

    let context = require_context().await?;
    let db = &state().db;
    let id = parse_id(&event_id, EventId::parse)?;
    let event = db
        .require_own_event(&context, &id)
        .await
        .map_err(to_server_error)?;

    let draft = EventDraft {
        title: event.title.clone(),
        period: cobalt_core::models::common::TimeRange {
            start_at: parse_time(&start_at)?,
            end_at: parse_time(&end_at)?,
            all_day: event.period.all_day,
        },
        location: event.location.clone(),
        note: event.note.clone(),
        visibility: event.visibility,
        recurrence: event.recurrence.clone(),
        participants: event.participants.clone(),
        notify_by_mail: event.notify_by_mail,
    };

    let moved = db
        .update_event(
            &context,
            &id,
            parse_optional_time(&occurrence_start)?,
            draft,
            parse_scope(&scope)?,
        )
        .await
        .map_err(to_server_error)?;
    announce_event(db, &moved, EventNotice::Changed).await;
    Ok(())
}

/// The taken spans of several people, for the comparison view (S-09-3).
///
/// Only times travel: comparing availability never needs to know what anyone
/// is doing, so nothing else is put in the answer.
#[server(CompareAvailability, "/api")]
pub async fn compare_availability(
    from: String,
    to: String,
    subjects: String,
) -> Result<Vec<AvailabilityRow>, ServerFnError> {
    use crate::server_fns::guard::{require_context, require_session, state};
    use crate::server_fns::support::{parse_id, split_list, to_server_error};
    use crate::server_fns::views::BusySpan;
    use cobalt_core::ids::UserId;

    let session = require_session().await?;
    let context = require_context().await?;
    let db = &state().db;
    let window = parse_window(&from, &to)?;

    let mut wanted: Vec<UserId> = vec![session.user.clone()];
    for raw in split_list(&subjects) {
        let id = parse_id(&raw, UserId::parse)?;
        if !wanted.contains(&id) {
            wanted.push(id);
        }
    }

    let mut rows = Vec::new();
    for user in wanted {
        let dated = db
            .events_in_window(&context, std::slice::from_ref(&user), window.clone())
            .await
            .map_err(to_server_error)?;
        rows.push(AvailabilityRow {
            name: display_name_of(db, &user).await,
            user_id: user.as_str().to_string(),
            busy: dated
                .into_iter()
                .map(|held| BusySpan {
                    start_at: held.occurrence.period.start_at.to_rfc3339(),
                    end_at: held.occurrence.period.end_at.to_rfc3339(),
                })
                .collect(),
        });
    }
    Ok(rows)
}

// --- server-side helpers ----------------------------------------------------

/// Which notification a change to an event calls for.
#[cfg(feature = "ssr")]
enum EventNotice {
    Invited,
    Changed,
    Cancelled,
}

/// Turn one dated event into the block the calendar draws, cut to what the
/// viewer may see.
#[cfg(feature = "ssr")]
async fn to_block(
    db: &cobalt_db::Db,
    context: &cobalt_core::authz::AuthContext,
    held: cobalt_db::DatedEvent,
) -> CalendarBlock {
    use cobalt_core::authz::{can_modify_event, EventAccess};

    let full_or_title = matches!(held.access, EventAccess::Full | EventAccess::TitleOnly);
    CalendarBlock {
        event_id: held.event.id.as_str().to_string(),
        occurrence_start: held.occurrence.occurrence_start.to_rfc3339(),
        start_at: held.occurrence.period.start_at.to_rfc3339(),
        end_at: held.occurrence.period.end_at.to_rfc3339(),
        all_day: held.occurrence.period.all_day,
        // 「予定あり」の相手には、そもそも件名を入れない。
        title: full_or_title.then(|| held.occurrence.title.clone()),
        location: full_or_title
            .then(|| held.occurrence.location.clone())
            .flatten(),
        owner_name: display_name_of(db, &held.event.organizer).await,
        owner_id: held.event.organizer.as_str().to_string(),
        openable: full_or_title,
        editable: can_modify_event(context, &held.event),
        has_meeting: held.event.meeting.is_some(),
        modified: held.occurrence.modified,
        repeating: held.event.recurrence.is_some(),
    }
}

/// The occurrence the detail view was opened for.
#[cfg(feature = "ssr")]
fn occurrence_of(
    event: &cobalt_core::models::schedule::Event,
    exceptions: &[cobalt_core::models::schedule::EventException],
    occurrence_start: &str,
) -> Option<cobalt_core::recurrence::Occurrence> {
    use cobalt_core::models::common::TimeRange;
    use cobalt_core::recurrence::occurrences_in;

    let start = parse_time(occurrence_start).ok()?;
    // A window of exactly that instant plus a moment finds the one occurrence.
    let window = TimeRange {
        start_at: start,
        end_at: start + chrono::Duration::seconds(1),
        all_day: false,
    };
    occurrences_in(event, exceptions, window)
        .into_iter()
        .find(|found| found.occurrence_start == start)
}

/// Read the calendar window, refusing one that is inverted or absurdly wide.
#[cfg(feature = "ssr")]
fn parse_window(
    from: &str,
    to: &str,
) -> Result<cobalt_core::models::common::TimeRange, ServerFnError> {
    use cobalt_core::models::common::TimeRange;

    /// Widest window a calendar may ask for at once.
    ///
    /// The month view is the largest the screen offers; a wider request would
    /// only be a way to make the server expand every rule it holds.
    const WINDOW_MAX_DAYS: i64 = 62;

    let window = TimeRange {
        start_at: parse_time(from)?,
        end_at: parse_time(to)?,
        all_day: false,
    };
    if window.end_at <= window.start_at {
        return Err(ServerFnError::new(
            cobalt_core::messages::EVENT_END_BEFORE_START,
        ));
    }
    if window.end_at - window.start_at > chrono::Duration::days(WINDOW_MAX_DAYS) {
        return Err(ServerFnError::new("表示できる期間の上限を超えています"));
    }
    Ok(window)
}

/// Read an RFC 3339 timestamp.
#[cfg(feature = "ssr")]
fn parse_time(raw: &str) -> Result<chrono::DateTime<chrono::Utc>, ServerFnError> {
    chrono::DateTime::parse_from_rfc3339(raw)
        .map(|at| at.with_timezone(&chrono::Utc))
        .map_err(|_| ServerFnError::new("日時の形式が正しくありません"))
}

/// Read a timestamp that may be absent.
#[cfg(feature = "ssr")]
fn parse_optional_time(raw: &str) -> Result<Option<chrono::DateTime<chrono::Utc>>, ServerFnError> {
    if raw.trim().is_empty() {
        return Ok(None);
    }
    parse_time(raw).map(Some)
}

/// Read the scope the confirmation dialog chose.
#[cfg(feature = "ssr")]
fn parse_scope(raw: &str) -> Result<cobalt_db::Scope, ServerFnError> {
    match raw {
        "this" => Ok(cobalt_db::Scope::ThisOne),
        "following" => Ok(cobalt_db::Scope::ThisAndFollowing),
        "all" | "" => Ok(cobalt_db::Scope::All),
        _ => Err(ServerFnError::new(cobalt_core::messages::INVALID_ID)),
    }
}

/// Assemble the draft the form submitted.
#[cfg(feature = "ssr")]
#[allow(clippy::too_many_arguments)]
fn build_draft(
    title: String,
    start_at: String,
    end_at: String,
    all_day: bool,
    location: String,
    note: String,
    visibility: String,
    participants: String,
    notify_by_mail: bool,
    recurrence: String,
) -> Result<cobalt_db::EventDraft, ServerFnError> {
    use cobalt_core::models::common::TimeRange;
    use cobalt_core::models::schedule::EventVisibility;
    use cobalt_db::EventDraft;

    // 空欄は「形式が正しくありません」ではなく、§5 が定めた文言で返す。
    // 終了日時に空欄専用の文言は無いので、その欄の唯一の文言を使う。
    if start_at.trim().is_empty() {
        return Err(ServerFnError::new(
            cobalt_core::messages::EVENT_START_REQUIRED,
        ));
    }
    if end_at.trim().is_empty() {
        return Err(ServerFnError::new(
            cobalt_core::messages::EVENT_END_BEFORE_START,
        ));
    }

    Ok(EventDraft {
        title,
        period: TimeRange {
            start_at: parse_time(&start_at)?,
            end_at: parse_time(&end_at)?,
            all_day,
        },
        location: (!location.trim().is_empty()).then(|| location.trim().to_string()),
        note: (!note.trim().is_empty()).then(|| note.trim().to_string()),
        visibility: match visibility.as_str() {
            "private" => EventVisibility::Private,
            _ => EventVisibility::Title,
        },
        recurrence: parse_recurrence(&recurrence)?,
        participants: parse_participants(&participants)?,
        notify_by_mail,
    })
}

/// Read the participants, sent as `kind:id` items separated by commas.
#[cfg(feature = "ssr")]
fn parse_participants(
    raw: &str,
) -> Result<Vec<cobalt_core::models::common::PrincipalRef>, ServerFnError> {
    use crate::server_fns::support::{parse_id, split_list};
    use cobalt_core::ids::{DepartmentId, OrganizationId, UserId};
    use cobalt_core::models::common::PrincipalRef;

    let mut found = Vec::new();
    for item in split_list(raw) {
        let Some((kind, target)) = item.split_once(':') else {
            return Err(ServerFnError::new(cobalt_core::messages::INVALID_ID));
        };
        found.push(match kind {
            "organization" => PrincipalRef::Organization(parse_id(target, OrganizationId::parse)?),
            "department" => PrincipalRef::Department(parse_id(target, DepartmentId::parse)?),
            "user" => PrincipalRef::User(parse_id(target, UserId::parse)?),
            _ => return Err(ServerFnError::new(cobalt_core::messages::INVALID_ID)),
        });
    }
    Ok(found)
}

/// Read the recurrence, sent as `frequency:interval:end_kind:value`.
///
/// Empty means a one-off event.
#[cfg(feature = "ssr")]
fn parse_recurrence(
    raw: &str,
) -> Result<Option<cobalt_core::models::common::RecurrenceRule>, ServerFnError> {
    use cobalt_core::models::common::{RecurrenceEnd, RecurrenceFrequency, RecurrenceRule};

    if raw.trim().is_empty() {
        return Ok(None);
    }
    let parts: Vec<&str> = raw.split(':').collect();
    let [frequency, interval, end_kind, value] = parts.as_slice() else {
        return Err(ServerFnError::new(cobalt_core::messages::INVALID_ID));
    };

    let frequency = match *frequency {
        "daily" => RecurrenceFrequency::Daily,
        "weekly" => RecurrenceFrequency::Weekly,
        "monthly" => RecurrenceFrequency::Monthly,
        "yearly" => RecurrenceFrequency::Yearly,
        _ => return Err(ServerFnError::new(cobalt_core::messages::INVALID_ID)),
    };
    let (end_kind, count, until) = match *end_kind {
        "never" => (RecurrenceEnd::Never, None, None),
        "count" => (RecurrenceEnd::Count, Some(value.parse().unwrap_or(0)), None),
        "until" => (RecurrenceEnd::Until, None, Some(parse_time(value)?)),
        _ => return Err(ServerFnError::new(cobalt_core::messages::INVALID_ID)),
    };

    Ok(Some(RecurrenceRule {
        frequency,
        interval: interval.parse().unwrap_or(1).max(1),
        by_weekday: Vec::new(),
        by_monthday: None,
        end_kind,
        count,
        until,
    }))
}

/// Turn a stored rule into what the form shows.
#[cfg(feature = "ssr")]
fn to_recurrence_form(
    rule: &cobalt_core::models::common::RecurrenceRule,
) -> crate::server_fns::views::RecurrenceForm {
    use cobalt_core::models::common::{RecurrenceEnd, RecurrenceFrequency};

    crate::server_fns::views::RecurrenceForm {
        frequency: match rule.frequency {
            RecurrenceFrequency::Daily => "daily",
            RecurrenceFrequency::Weekly => "weekly",
            RecurrenceFrequency::Monthly => "monthly",
            RecurrenceFrequency::Yearly => "yearly",
        }
        .to_string(),
        interval: rule.interval,
        end_kind: match rule.end_kind {
            RecurrenceEnd::Never => "never",
            RecurrenceEnd::Count => "count",
            RecurrenceEnd::Until => "until",
        }
        .to_string(),
        count: rule.count,
        until: rule.until.map(|at| at.format("%Y-%m-%d").to_string()),
    }
}

/// Resolve the invited principals into rows the form can list.
#[cfg(feature = "ssr")]
async fn participant_rows(
    db: &cobalt_db::Db,
    participants: &[cobalt_core::models::common::PrincipalRef],
) -> Vec<crate::server_fns::views::ParticipantRow> {
    use crate::server_fns::views::{ParticipantRow, PrincipalKind};
    use cobalt_core::models::common::PrincipalRef;

    let mut rows = Vec::new();
    for participant in participants {
        let (kind, id, name) = match participant {
            PrincipalRef::Organization(id) => (
                PrincipalKind::Organization,
                id.as_str().to_string(),
                db.find_organization(id)
                    .await
                    .ok()
                    .flatten()
                    .map_or_else(deleted_label, |record| record.name),
            ),
            PrincipalRef::Department(id) => (
                PrincipalKind::Department,
                id.as_str().to_string(),
                db.find_department(id)
                    .await
                    .ok()
                    .flatten()
                    .map_or_else(deleted_label, |record| record.name),
            ),
            PrincipalRef::User(id) => (
                PrincipalKind::User,
                id.as_str().to_string(),
                display_name_of(db, id).await,
            ),
        };
        rows.push(ParticipantRow {
            kind,
            principal_id: id,
            name,
        });
    }
    rows
}

/// A user's name, with 「（削除済み）」 once they are disabled.
#[cfg(feature = "ssr")]
async fn display_name_of(db: &cobalt_db::Db, user: &cobalt_core::ids::UserId) -> String {
    db.find_user(user)
        .await
        .ok()
        .flatten()
        .map_or_else(deleted_label, |record| record.display_name_with_state())
}

/// What to show where a record used to be.
#[cfg(feature = "ssr")]
fn deleted_label() -> String {
    cobalt_core::messages::DELETED_SUFFIX.to_string()
}

/// Tell the participants what happened (`design/08_notification.md` §1).
///
/// The summary names the event and the organizer; a private event's title is
/// still carried, because a notification only ever goes to the people invited
/// to it, and §8.1 gives a participant the whole event.
#[cfg(feature = "ssr")]
async fn announce_event(
    db: &cobalt_db::Db,
    event: &cobalt_core::models::schedule::Event,
    notice: EventNotice,
) {
    use cobalt_core::models::notification::{NotificationCategory, NotificationSource};
    use cobalt_db::NewNotification;

    let mut recipients = Vec::new();
    for participant in &event.participants {
        let Ok(users) = db.expand_principal(participant).await else {
            continue;
        };
        for user in users {
            if user != event.organizer && !recipients.contains(&user) {
                recipients.push(user);
            }
        }
    }
    if recipients.is_empty() {
        return;
    }

    let organizer = display_name_of(db, &event.organizer).await;
    let (category, summary) = match notice {
        EventNotice::Invited => (
            NotificationCategory::EventInvite,
            format!("{organizer} さんが「{}」に招待しました", event.title),
        ),
        EventNotice::Changed => (
            NotificationCategory::EventChange,
            format!("「{}」の予定が変更されました", event.title),
        ),
        EventNotice::Cancelled => (
            NotificationCategory::EventChange,
            format!("「{}」の予定が取り消されました", event.title),
        ),
    };

    let source = event.id.as_str().to_string();
    let _ = db
        .notify(
            &recipients,
            &NewNotification {
                category,
                source_kind: NotificationSource::Event,
                source: &source,
                actor: Some(&event.organizer),
                summary: &summary,
            },
        )
        .await;
}
