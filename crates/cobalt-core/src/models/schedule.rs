//! Calendar events and their recurrence exceptions
//! (`design/07_data_model.md` §7.1–§7.2).

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::ids::{EventExceptionId, EventId, MeetingId, OrganizationId, UserId};
use crate::models::common::{Meta, PrincipalRef, RecurrenceRule, TimeRange};

/// How much of an event other members of the organization may see
/// (`design/08_authz.md` §8.1, confirmed 2026-08-08).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EventVisibility {
    /// 表題まで公開 — title, time and place are visible to the organization.
    Title,
    /// 非公開 — others see only that the time is taken.
    Private,
}

/// A single or repeating appointment.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Event {
    pub id: EventId,
    pub organizer: UserId,
    /// The organizer's organization, which bounds who may look at the event.
    pub organization: OrganizationId,
    pub title: String,
    /// The single occurrence, or the first one of a recurrence.
    pub period: TimeRange,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub location: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    pub visibility: EventVisibility,
    /// Empty for a one-off event. Occurrences are derived, never stored
    /// (`design/09_runtime_spec.md` §5.1).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recurrence: Option<RecurrenceRule>,
    /// Users and departments of the organizer's own organization only — an
    /// invitation never crosses a tenant boundary (`design/08_authz.md` §8.2).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub participants: Vec<PrincipalRef>,
    pub notify_by_mail: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub meeting: Option<MeetingId>,
    #[serde(flatten)]
    pub meta: Meta,
}

/// Whether an exception changes an occurrence or removes it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExceptionKind {
    Modified,
    Cancelled,
}

/// The fields an exception overrides on one occurrence.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct EventOverride {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub period: Option<TimeRange>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub location: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub participants: Option<Vec<PrincipalRef>>,
}

/// One occurrence of a recurrence that was changed or removed
/// (`design/09_runtime_spec.md` §5.2).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EventException {
    pub id: EventExceptionId,
    pub event: EventId,
    /// Start time the rule produces for the occurrence, which identifies it.
    pub occurrence_start: DateTime<Utc>,
    pub kind: ExceptionKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub override_values: Option<EventOverride>,
    #[serde(flatten)]
    pub meta: Meta,
}
