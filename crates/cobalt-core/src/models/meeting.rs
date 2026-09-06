//! Web meetings and who took part (`design/07_data_model.md` §7.3–§7.4).

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::ids::{MeetingId, OrganizationId, ParticipationId, StorageNodeId, UserId};
use crate::models::common::{Meta, PrincipalRef};

/// Stage of a meeting's life (`design/09_runtime_spec.md` §6.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MeetingStatus {
    Scheduled,
    Active,
    Ended,
}

/// A meeting room with its own join URL.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Meeting {
    pub id: MeetingId,
    pub host: UserId,
    /// The host's organization; decides where recordings are written.
    pub organization: OrganizationId,
    pub title: String,
    /// Unguessable and unique; forms the join URL. Anyone holding it may ask
    /// to join as a guest (`design/08_authz.md` §9).
    pub join_url_token: String,
    /// Invitations may cross organizations, unlike calendar invitations.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub invited: Vec<PrincipalRef>,
    pub status: MeetingStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started_at: Option<DateTime<Utc>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ended_at: Option<DateTime<Utc>>,
    /// `<organization name>/<meeting id>/`, made together with the meeting.
    pub recording_dir: StorageNodeId,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub recordings: Vec<StorageNodeId>,
    #[serde(flatten)]
    pub meta: Meta,
}

/// In what capacity someone is in the room.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ParticipantRole {
    Host,
    Invited,
    Guest,
}

/// Where a participant stands: guests wait until the host decides.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ParticipantState {
    Waiting,
    Admitted,
    Rejected,
    Left,
}

/// One person's participation in one meeting.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MeetingParticipation {
    pub id: ParticipationId,
    pub meeting: MeetingId,
    /// Guests are logged-in cobalt users too, so this is always a user.
    pub user: UserId,
    pub role: ParticipantRole,
    pub state: ParticipantState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub joined_at: Option<DateTime<Utc>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub left_at: Option<DateTime<Utc>>,
    #[serde(flatten)]
    pub meta: Meta,
}
