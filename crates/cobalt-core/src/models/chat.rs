//! Chat spaces, messages, reactions and read marks
//! (`design/07_data_model.md` §4).

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::ids::{
    ChatSpaceId, MessageId, OrganizationId, ReactionId, ReadMarkId, StorageNodeId, UserId,
};
use crate::models::common::{AttachmentRef, Meta, PermissionEntry, PrincipalRef};

/// A conversation. Organizations and departments may be members, in which case
/// the actual participants follow affiliation changes automatically (confirmed
/// 2026-08-08).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChatSpace {
    pub id: ChatSpaceId,
    pub name: String,
    /// The creator's organization; decides where attachments are stored.
    pub owner_organization: OrganizationId,
    /// At least one entry must be `edit`; the creator gets one at creation.
    pub members: Vec<PermissionEntry>,
    /// `<organization name>/<space id>/`, made together with the space.
    pub attachment_dir: StorageNodeId,
    #[serde(flatten)]
    pub meta: Meta,
}

/// One utterance in a space (`design/07_data_model.md` §4.2).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Message {
    pub id: MessageId,
    pub space: ChatSpaceId,
    pub author: UserId,
    /// Markdown, up to 10,000 characters. May be empty when an attachment is
    /// present.
    pub body: String,
    /// The message this one replies to. Threads are one level deep.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<MessageId>,
    /// Mention targets resolved at send time; unresolvable text stays plain
    /// (`design/09_runtime_spec.md` §4.1).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub mentions: Vec<PrincipalRef>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub attachments: Vec<AttachmentRef>,
    /// Present once edited; the UI then shows 「編集済み」.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub edited_at: Option<DateTime<Utc>>,
    /// Withdrawn by its author. The row is kept but body, attachments and
    /// reactions stop being shown.
    pub revoked: bool,
    pub sent_at: DateTime<Utc>,
    #[serde(flatten)]
    pub meta: Meta,
}

/// An emoji response to a message. Removed outright when taken back.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Reaction {
    pub id: ReactionId,
    pub message: MessageId,
    pub user: UserId,
    pub emoji: String,
    pub reacted_at: DateTime<Utc>,
}

/// How far one user has read one space (`design/07_data_model.md` §4.4).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReadMark {
    pub id: ReadMarkId,
    pub space: ChatSpaceId,
    pub user: UserId,
    pub last_read_message: MessageId,
    pub read_at: DateTime<Utc>,
}
