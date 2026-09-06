//! Events and their recurrence exceptions (F-10, screen S-09).
//!
//! Occurrences are never stored. A repeating event is one record plus a rule,
//! and the calendar asks [`cobalt_core::recurrence`] for the occurrences that
//! fall in the window it is drawing (`design/09_runtime_spec.md` §5.1). What
//! this module adds is everything that needs the database: which events a
//! person may see, and the three ways an edit can be scoped (§5.3).
//!
//! An invitation never crosses a tenant boundary (`design/08_authz.md` §8.2),
//! and an event of another organization is not visible at all — so the whole
//! module works within one organization.

use chrono::{Duration, Utc};
use cobalt_core::authz::{can_modify_event, event_access, AuthContext, EventAccess};
use cobalt_core::ids::{EventExceptionId, EventId, OrganizationId, UserId};
use cobalt_core::messages;
use cobalt_core::models::common::{ActorRef, Meta, PrincipalRef, RecurrenceEnd, TimeRange};
use cobalt_core::models::schedule::{Event, EventException, EventOverride, ExceptionKind};
use cobalt_core::recurrence::{occurrences_in, Occurrence};

use crate::error::{DbError, DbResult};
use crate::rows::{first_row_to_model, rows_to_models, SELECT_ID};
use crate::store::Db;

/// Which occurrences an edit or a deletion applies to
/// (`design/09_runtime_spec.md` §5.3).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scope {
    /// この回のみ — recorded as an exception.
    ThisOne,
    /// この回以降すべて — the series is cut here and a new one begins.
    ThisAndFollowing,
    /// すべて — the event itself changes.
    All,
}

/// One occurrence together with the event it came from.
///
/// The calendar needs both: the occurrence for the block it draws, and the
/// event for the identity, the organizer and the meeting link.
#[derive(Debug, Clone)]
pub struct DatedEvent {
    pub event: Event,
    pub occurrence: Occurrence,
    /// How much of it this viewer may see (`design/08_authz.md` §8.1).
    pub access: EventAccess,
}

impl Db {
    /// One event, whatever its state.
    ///
    /// # Errors
    /// Propagates a database or serialisation failure.
    pub async fn find_event(&self, id: &EventId) -> DbResult<Option<Event>> {
        let rows: Vec<serde_json::Value> = self
            .inner
            .query(format!(
                "SELECT {SELECT_ID} FROM type::record('event', $key)"
            ))
            .bind(("key", id.as_str().to_string()))
            .await?
            .take(0)?;
        first_row_to_model(rows)
    }

    /// Every active event, for the timed-notification job only
    /// (`design/08_notification.md` §7), which runs without a caller.
    ///
    /// # Errors
    /// Propagates a database or serialisation failure.
    pub async fn all_active_events(&self) -> DbResult<Vec<Event>> {
        let rows: Vec<serde_json::Value> = self
            .inner
            .query(format!(
                "SELECT {SELECT_ID} FROM event WHERE disabled = false"
            ))
            .await?
            .take(0)?;
        rows_to_models(rows)
    }

    /// Fetch an event the viewer may see something of, refusing without
    /// revealing whether it exists (`design/08_authz.md` §11).
    ///
    /// # Errors
    /// [`DbError::Domain`] carrying 「この情報を参照する権限がありません」.
    pub async fn require_visible_event(
        &self,
        context: &AuthContext,
        id: &EventId,
    ) -> DbResult<Event> {
        self.find_event(id)
            .await?
            .filter(|event| event.meta.is_active())
            .filter(|event| event_access(context, event) != EventAccess::None)
            .ok_or_else(|| DbError::conflict(messages::FORBIDDEN))
    }

    /// Fetch an event the viewer may change — the organizer alone (§8.1).
    ///
    /// # Errors
    /// [`DbError::Domain`] with the same refusal as an invisible event, so the
    /// two cannot be told apart.
    pub async fn require_own_event(&self, context: &AuthContext, id: &EventId) -> DbResult<Event> {
        let event = self.require_visible_event(context, id).await?;
        if !can_modify_event(context, &event) {
            return Err(DbError::conflict(messages::FORBIDDEN));
        }
        Ok(event)
    }

    /// The occurrences the viewer may see in `window`, for the calendars of
    /// `subjects` (`design/screen_schedule.md` C-09-05).
    ///
    /// An empty `subjects` means the viewer's own calendar. Every event is
    /// judged individually, so the answer already carries what may be shown of
    /// each one — a caller cannot forget to check.
    ///
    /// # Errors
    /// Propagates a database or serialisation failure.
    pub async fn events_in_window(
        &self,
        context: &AuthContext,
        subjects: &[UserId],
        window: TimeRange,
    ) -> DbResult<Vec<DatedEvent>> {
        // Only the organizations the viewer belongs to can hold events they may
        // see, so the query never leaves the tenant boundary (§8.1).
        let organizations: Vec<String> = context
            .organizations
            .iter()
            .map(|id| id.as_str().to_string())
            .collect();
        if organizations.is_empty() {
            return Ok(Vec::new());
        }

        let rows: Vec<serde_json::Value> = self
            .inner
            .query(format!(
                "SELECT {SELECT_ID} FROM event \
                 WHERE organization IN $organizations AND disabled = false"
            ))
            .bind(("organizations", organizations))
            .await?
            .take(0)?;
        let events: Vec<Event> = rows_to_models(rows)?;

        let mut found = Vec::new();
        for event in events {
            // Whose calendar this belongs on: the organizer's, and everyone
            // invited. A viewer looking at one colleague should not see a
            // third party's event just because they share an organization.
            if !subjects.is_empty() && !self.concerns_any(&event, subjects).await? {
                continue;
            }
            let access = event_access(context, &event);
            if access == EventAccess::None {
                continue;
            }
            let exceptions = self.exceptions_of(&event.id).await?;
            for occurrence in occurrences_in(&event, &exceptions, window.clone()) {
                found.push(DatedEvent {
                    event: event.clone(),
                    occurrence,
                    access,
                });
            }
        }
        found.sort_by_key(|dated| dated.occurrence.period.start_at);
        Ok(found)
    }

    /// Whether an event belongs on the calendar of any of `subjects`.
    async fn concerns_any(&self, event: &Event, subjects: &[UserId]) -> DbResult<bool> {
        if subjects.contains(&event.organizer) {
            return Ok(true);
        }
        for participant in &event.participants {
            for user in self.expand_principal(participant).await? {
                if subjects.contains(&user) {
                    return Ok(true);
                }
            }
        }
        Ok(false)
    }

    /// The exceptions recorded for one event.
    ///
    /// # Errors
    /// Propagates a database or serialisation failure.
    pub async fn exceptions_of(&self, event: &EventId) -> DbResult<Vec<EventException>> {
        let rows: Vec<serde_json::Value> = self
            .inner
            .query(format!(
                "SELECT {SELECT_ID} FROM event_exception WHERE event = $event"
            ))
            .bind(("event", event.as_str().to_string()))
            .await?
            .take(0)?;
        rows_to_models(rows)
    }

    /// Create an event (E-09-05).
    ///
    /// # Errors
    /// [`DbError::Domain`] when the caller belongs to no organization, or a
    /// participant is outside it (§8.2).
    pub async fn create_event(&self, context: &AuthContext, draft: EventDraft) -> DbResult<Event> {
        let organization = self.home_organization_for_event(context).await?;
        self.check_participants(&organization, &draft.participants)
            .await?;
        draft.validate()?;

        let now = Utc::now();
        let event = Event {
            id: EventId::generate(),
            organizer: context.user.clone(),
            organization,
            title: draft.title,
            period: draft.period,
            location: draft.location,
            note: draft.note,
            visibility: draft.visibility,
            recurrence: draft.recurrence,
            participants: draft.participants,
            notify_by_mail: draft.notify_by_mail,
            meeting: None,
            meta: Meta::created(ActorRef::User(context.user.clone()), now),
        };
        self.save_event(&event).await?;
        Ok(event)
    }

    /// Change an event, as far as `scope` reaches (§5.3).
    ///
    /// Returns the event the caller should now be looking at: the original for
    /// 「すべて」 and 「この回のみ」, the newly split one for
    /// 「この回以降すべて」.
    ///
    /// # Errors
    /// [`DbError::Domain`] when the caller is not the organizer, or a
    /// participant is outside the organization.
    pub async fn update_event(
        &self,
        context: &AuthContext,
        id: &EventId,
        occurrence_start: Option<chrono::DateTime<Utc>>,
        draft: EventDraft,
        scope: Scope,
    ) -> DbResult<Event> {
        let event = self.require_own_event(context, id).await?;
        self.check_participants(&event.organization, &draft.participants)
            .await?;
        draft.validate()?;

        // A one-off event has only one occurrence, so the scope cannot matter.
        let scope = if event.recurrence.is_none() {
            Scope::All
        } else {
            scope
        };

        match scope {
            Scope::All => self.update_whole_event(context, event, draft).await,
            Scope::ThisOne => {
                let start = occurrence_start
                    .ok_or_else(|| DbError::conflict("どの回を変更するかが指定されていません"))?;
                self.record_exception(context, &event, start, ExceptionKind::Modified, Some(draft))
                    .await?;
                Ok(event)
            }
            Scope::ThisAndFollowing => {
                let start = occurrence_start
                    .ok_or_else(|| DbError::conflict("どの回から変更するかが指定されていません"))?;
                self.split_series(context, event, start, draft).await
            }
        }
    }

    /// 「すべて」 — the event itself changes.
    ///
    /// When the timing rule moves, the recorded exceptions are discarded:
    /// each one is keyed by the start time the old rule produced, and those
    /// occurrences no longer exist (§5.3).
    async fn update_whole_event(
        &self,
        context: &AuthContext,
        mut event: Event,
        draft: EventDraft,
    ) -> DbResult<Event> {
        let timing_moved = event.period != draft.period || event.recurrence != draft.recurrence;

        event.title = draft.title;
        event.period = draft.period;
        event.location = draft.location;
        event.note = draft.note;
        event.visibility = draft.visibility;
        event.recurrence = draft.recurrence;
        event.participants = draft.participants;
        event.notify_by_mail = draft.notify_by_mail;
        event
            .meta
            .touch(ActorRef::User(context.user.clone()), Utc::now());
        self.save_event(&event).await?;

        if timing_moved {
            self.discard_exceptions(&event.id).await?;
            // 回の時刻が変わったので、生成済みの判定も解く（08_notification §7）。
            self.clear_event_reminders(event.id.as_str()).await?;
        }
        Ok(event)
    }

    /// 「この回以降すべて」 — cut the series and start a new one (§5.3).
    ///
    /// The original stops just before this occurrence, and a new event carries
    /// the change forward. Exceptions from this occurrence onwards move to the
    /// new event, because that is where those occurrences now live.
    async fn split_series(
        &self,
        context: &AuthContext,
        mut original: Event,
        from: chrono::DateTime<Utc>,
        draft: EventDraft,
    ) -> DbResult<Event> {
        let now = Utc::now();

        // The tail becomes its own event, starting at the occurrence chosen.
        let successor = Event {
            id: EventId::generate(),
            organizer: original.organizer.clone(),
            organization: original.organization.clone(),
            title: draft.title,
            period: draft.period,
            location: draft.location,
            note: draft.note,
            visibility: draft.visibility,
            recurrence: draft.recurrence,
            participants: draft.participants,
            notify_by_mail: draft.notify_by_mail,
            meeting: original.meeting.clone(),
            meta: Meta::created(ActorRef::User(context.user.clone()), now),
        };
        self.save_event(&successor).await?;

        // The original now ends just before the split.
        if let Some(rule) = &mut original.recurrence {
            rule.end_kind = RecurrenceEnd::Until;
            rule.count = None;
            rule.until = Some(from - Duration::seconds(1));
        }
        original
            .meta
            .touch(ActorRef::User(context.user.clone()), now);
        self.save_event(&original).await?;

        // Exceptions at or after the split describe occurrences that belong to
        // the successor now.
        for mut exception in self.exceptions_of(&original.id).await? {
            if exception.occurrence_start < from {
                continue;
            }
            exception.event = successor.id.clone();
            self.save_exception(&exception).await?;
        }
        Ok(successor)
    }

    /// Delete an event, as far as `scope` reaches (E-09-19, §5.3).
    ///
    /// # Errors
    /// [`DbError::Domain`] when the caller is not the organizer.
    pub async fn delete_event(
        &self,
        context: &AuthContext,
        id: &EventId,
        occurrence_start: Option<chrono::DateTime<Utc>>,
        scope: Scope,
    ) -> DbResult<()> {
        let mut event = self.require_own_event(context, id).await?;
        let scope = if event.recurrence.is_none() {
            Scope::All
        } else {
            scope
        };

        match scope {
            Scope::All => {
                event
                    .meta
                    .disable(ActorRef::User(context.user.clone()), Utc::now());
                self.save_event(&event).await
            }
            Scope::ThisOne => {
                let start = occurrence_start
                    .ok_or_else(|| DbError::conflict("どの回を削除するかが指定されていません"))?;
                self.record_exception(context, &event, start, ExceptionKind::Cancelled, None)
                    .await?;
                Ok(())
            }
            Scope::ThisAndFollowing => {
                let start = occurrence_start
                    .ok_or_else(|| DbError::conflict("どの回から削除するかが指定されていません"))?;
                // Cutting the series short is the deletion: no successor is
                // made, so nothing after this occurrence exists any more.
                if let Some(rule) = &mut event.recurrence {
                    rule.end_kind = RecurrenceEnd::Until;
                    rule.count = None;
                    rule.until = Some(start - Duration::seconds(1));
                }
                event
                    .meta
                    .touch(ActorRef::User(context.user.clone()), Utc::now());
                self.save_event(&event).await?;
                self.drop_exceptions_from(&event.id, start).await
            }
        }
    }

    /// Record — or update — the exception for one occurrence.
    async fn record_exception(
        &self,
        context: &AuthContext,
        event: &Event,
        occurrence_start: chrono::DateTime<Utc>,
        kind: ExceptionKind,
        draft: Option<EventDraft>,
    ) -> DbResult<()> {
        let held = self
            .exceptions_of(&event.id)
            .await?
            .into_iter()
            .find(|exception| exception.occurrence_start == occurrence_start);

        let override_values = draft.map(|draft| EventOverride {
            period: Some(draft.period),
            title: Some(draft.title),
            location: draft.location,
            note: draft.note,
            participants: Some(draft.participants),
        });

        let now = Utc::now();
        let exception = match held {
            Some(mut existing) => {
                existing.kind = kind;
                existing.override_values = override_values;
                existing
                    .meta
                    .touch(ActorRef::User(context.user.clone()), now);
                existing
            }
            None => EventException {
                id: EventExceptionId::generate(),
                event: event.id.clone(),
                occurrence_start,
                kind,
                override_values,
                meta: Meta::created(ActorRef::User(context.user.clone()), now),
            },
        };
        self.save_exception(&exception).await
    }

    /// Write an exception back.
    ///
    /// # Errors
    /// Propagates a database or serialisation failure.
    pub async fn save_exception(&self, exception: &EventException) -> DbResult<()> {
        let content = crate::rows::content_of(exception)?;
        self.inner
            .query("UPSERT type::record('event_exception', $key) CONTENT $content")
            .bind(("key", exception.id.as_str().to_string()))
            .bind(("content", content))
            .await?
            .check()?;
        Ok(())
    }

    /// Forget every exception of an event.
    async fn discard_exceptions(&self, event: &EventId) -> DbResult<()> {
        self.inner
            .query("DELETE event_exception WHERE event = $event")
            .bind(("event", event.as_str().to_string()))
            .await?
            .check()?;
        Ok(())
    }

    /// Forget the exceptions at or after one occurrence.
    async fn drop_exceptions_from(
        &self,
        event: &EventId,
        from: chrono::DateTime<Utc>,
    ) -> DbResult<()> {
        for exception in self.exceptions_of(event).await? {
            if exception.occurrence_start < from {
                continue;
            }
            self.inner
                .query("DELETE type::record('event_exception', $key)")
                .bind(("key", exception.id.as_str().to_string()))
                .await?
                .check()?;
        }
        Ok(())
    }

    /// Write an event back.
    ///
    /// # Errors
    /// Propagates a database or serialisation failure.
    pub async fn save_event(&self, event: &Event) -> DbResult<()> {
        let content = crate::rows::content_of(event)?;
        self.inner
            .query("UPSERT type::record('event', $key) CONTENT $content")
            .bind(("key", event.id.as_str().to_string()))
            .bind(("content", content))
            .await?
            .check()?;
        Ok(())
    }

    /// The organization a new event belongs to: the organizer's own.
    async fn home_organization_for_event(&self, context: &AuthContext) -> DbResult<OrganizationId> {
        let mut organizations: Vec<&OrganizationId> = context.organizations.iter().collect();
        organizations.sort_by_key(|organization| organization.as_str());
        organizations
            .first()
            .map(|organization| (*organization).clone())
            .ok_or_else(|| DbError::conflict(messages::AFFILIATION_REQUIRED))
    }

    /// Refuse a participant from outside the organizer's organization (§8.2).
    ///
    /// # Errors
    /// [`DbError::Domain`] with 「他組織のユーザーは招待できません」.
    async fn check_participants(
        &self,
        organization: &OrganizationId,
        participants: &[PrincipalRef],
    ) -> DbResult<()> {
        for participant in participants {
            let inside = match participant {
                PrincipalRef::Organization(id) => id == organization,
                PrincipalRef::Department(id) => self
                    .find_department(id)
                    .await?
                    .is_some_and(|department| department.organization == *organization),
                PrincipalRef::User(id) => self
                    .list_affiliations_of_user(id)
                    .await?
                    .iter()
                    .any(|affiliation| affiliation.organization == *organization),
            };
            if !inside {
                return Err(DbError::conflict(messages::EVENT_INVITE_OUTSIDE_ORG));
            }
        }
        Ok(())
    }
}

/// The fields a screen supplies when creating or changing an event.
///
/// Separate from [`Event`] because the organizer, the organization and the
/// identity are the server's to decide, never the form's.
#[derive(Debug, Clone)]
pub struct EventDraft {
    pub title: String,
    pub period: TimeRange,
    pub location: Option<String>,
    pub note: Option<String>,
    pub visibility: cobalt_core::models::schedule::EventVisibility,
    pub recurrence: Option<cobalt_core::models::common::RecurrenceRule>,
    pub participants: Vec<PrincipalRef>,
    pub notify_by_mail: bool,
}

impl EventDraft {
    /// Check the draft against `design/screen_schedule.md` §5.
    ///
    /// # Errors
    /// [`DbError::Domain`] naming the rule that failed.
    pub fn validate(&self) -> DbResult<()> {
        use cobalt_core::validation;

        let title = validation::normalize(&self.title);
        if title.is_empty() || title.chars().count() > validation::TITLE_MAX {
            return Err(DbError::conflict(messages::EVENT_TITLE_LENGTH));
        }
        validation::validate_period("period", &self.period)?;
        if let Some(location) = &self.location {
            if location.chars().count() > validation::EXTRA_INFO_MAX {
                return Err(DbError::conflict(messages::EVENT_LOCATION_LENGTH));
            }
        }
        if let Some(note) = &self.note {
            if note.chars().count() > validation::EVENT_NOTE_MAX {
                return Err(DbError::conflict(messages::EVENT_NOTE_LENGTH));
            }
        }
        if let Some(rule) = &self.recurrence {
            validation::validate_recurrence(rule, self.period.start_at)?;
        }
        Ok(())
    }
}
