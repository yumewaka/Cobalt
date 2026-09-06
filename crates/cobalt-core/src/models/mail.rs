//! The mail client's own records (`design/07_data_model.md` §6).
//!
//! Mail is strictly personal: no administrative authority reaches another
//! person's account (`design/08_authz.md` §7).

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::ids::{MailAccountId, MailFolderId, MailHeaderId, UserId};
use crate::models::common::{MailServerConfig, Meta};

/// One mail account belonging to one user. A user may hold several.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MailAccount {
    pub id: MailAccountId,
    pub user: UserId,
    /// Shown as the sender's name.
    pub display_name: String,
    pub address: String,
    /// IMAP or POP3.
    pub incoming: MailServerConfig,
    /// SMTP.
    pub outgoing: MailServerConfig,
    pub use_incoming_auth_for_smtp: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_sync_at: Option<DateTime<Utc>>,
    /// The most recent connection failure, shown as a badge on the account.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_error: Option<String>,
    /// Polling interval in minutes; 5 by default
    /// (`design/09_runtime_spec.md` §7).
    pub sync_interval_minutes: u32,
    #[serde(flatten)]
    pub meta: Meta,
}

/// What the folder is used for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MailFolderRole {
    Inbox,
    Sent,
    Drafts,
    Trash,
    Other,
}

/// A copy of one folder that exists on the mail server.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MailFolder {
    pub id: MailFolderId,
    pub account: MailAccountId,
    pub remote_name: String,
    pub role: MailFolderRole,
    pub unread_count: u32,
    #[serde(flatten)]
    pub meta: Meta,
}

/// Header fields of one mail, enough to draw the list
/// (`design/07_data_model.md` §6.3, confirmed 2026-08-08).
///
/// Bodies and attachments are deliberately not stored: they are fetched from
/// the server each time a mail is opened.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MailHeader {
    pub id: MailHeaderId,
    pub folder: MailFolderId,
    /// Identifier on the server, unique within the folder.
    pub remote_uid: String,
    pub from_address: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from_name: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub to_addresses: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subject: Option<String>,
    pub sent_at: DateTime<Utc>,
    pub has_attachment: bool,
    pub seen: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<u64>,
    #[serde(flatten)]
    pub meta: Meta,
}
