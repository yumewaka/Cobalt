//! Structures shared by several record types (`design/07_data_model.md` §2).

use chrono::{DateTime, NaiveTime, Utc};
use serde::{Deserialize, Serialize};

use crate::ids::{DepartmentId, OrganizationId, StorageNodeId, UserId};

/// Who performed a change. Records created by the system itself (bootstrap,
/// scheduled jobs) carry [`ActorRef::System`] rather than a user
/// (`design/07_data_model.md` §2.1).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "ref", rename_all = "snake_case")]
pub enum ActorRef {
    /// cobalt itself.
    System,
    /// A logged-in user.
    User(UserId),
}

impl ActorRef {
    /// The user behind the change, if it was not the system.
    pub fn user(&self) -> Option<&UserId> {
        match self {
            Self::System => None,
            Self::User(id) => Some(id),
        }
    }
}

/// The fields every record type carries (`design/07_data_model.md` §2.1).
///
/// Deletion is logical throughout cobalt: `disabled` is set instead of the row
/// being removed, so past records keep resolving (confirmed 2026-08-08).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Meta {
    pub created_at: DateTime<Utc>,
    pub created_by: ActorRef,
    pub updated_at: DateTime<Utc>,
    pub updated_by: ActorRef,
    pub disabled: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub disabled_at: Option<DateTime<Utc>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub disabled_by: Option<ActorRef>,
}

impl Meta {
    /// Metadata for a record being created now by `actor`.
    pub fn created(actor: ActorRef, now: DateTime<Utc>) -> Self {
        Self {
            created_at: now,
            created_by: actor.clone(),
            updated_at: now,
            updated_by: actor,
            disabled: false,
            disabled_at: None,
            disabled_by: None,
        }
    }

    /// Stamp an update by `actor`.
    pub fn touch(&mut self, actor: ActorRef, now: DateTime<Utc>) {
        self.updated_at = now;
        self.updated_by = actor;
    }

    /// Mark the record disabled (logical deletion).
    pub fn disable(&mut self, actor: ActorRef, now: DateTime<Utc>) {
        self.disabled = true;
        self.disabled_at = Some(now);
        self.disabled_by = Some(actor.clone());
        self.touch(actor, now);
    }

    /// Undo a logical deletion.
    pub fn enable(&mut self, actor: ActorRef, now: DateTime<Utc>) {
        self.disabled = false;
        self.disabled_at = None;
        self.disabled_by = None;
        self.touch(actor, now);
    }

    /// Whether the record is currently in force.
    pub fn is_active(&self) -> bool {
        !self.disabled
    }
}

/// Which of the three a principal is.
///
/// Separate from [`PrincipalRef`] because it is often needed without a
/// particular target in hand — a search that is limited to departments, a
/// picker that offers people only (`design/screen_search.md` §7).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PrincipalKind {
    Organization,
    Department,
    User,
}

impl PrincipalKind {
    /// The word for this kind, as the screens name it.
    pub fn label(self) -> &'static str {
        match self {
            Self::Organization => "組織",
            Self::Department => "部署",
            Self::User => "ユーザ",
        }
    }

    /// The stable text form, used where a kind travels as plain text.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Organization => "organization",
            Self::Department => "department",
            Self::User => "user",
        }
    }

    /// Read back what [`Self::as_str`] wrote. Anything else is `None`.
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim() {
            "organization" => Some(Self::Organization),
            "department" => Some(Self::Department),
            "user" => Some(Self::User),
            _ => None,
        }
    }
}

/// The target of a permission or a delivery: an organization, a department or
/// a user (`design/07_data_model.md` §2.2).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "kind", content = "ref", rename_all = "snake_case")]
pub enum PrincipalRef {
    Organization(OrganizationId),
    Department(DepartmentId),
    User(UserId),
}

impl PrincipalRef {
    /// The identifier as text, whatever the kind.
    pub fn id_str(&self) -> &str {
        match self {
            Self::Organization(id) => id.as_str(),
            Self::Department(id) => id.as_str(),
            Self::User(id) => id.as_str(),
        }
    }

    /// Which of the three this is.
    pub fn kind(&self) -> PrincipalKind {
        match self {
            Self::Organization(_) => PrincipalKind::Organization,
            Self::Department(_) => PrincipalKind::Department,
            Self::User(_) => PrincipalKind::User,
        }
    }
}

/// Strength of a permission over one resource (`design/07_data_model.md` §2.3).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PermissionLevel {
    /// 参照権限 — read only. Ordered below [`PermissionLevel::Edit`].
    View,
    /// 編集権限 — may change the resource.
    Edit,
}

impl PermissionLevel {
    /// Whether this level satisfies a requirement of `required`.
    ///
    /// The ordering is `edit > view`; there is no deny level
    /// (`design/08_authz.md` §2.3).
    pub fn satisfies(self, required: PermissionLevel) -> bool {
        self >= required
    }
}

/// One grant of a permission to one principal. The same structure expresses a
/// storage ACL entry, a chat space membership and a wiki publication scope
/// (`design/07_data_model.md` §2.3, confirmed 2026-08-08).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PermissionEntry {
    pub principal: PrincipalRef,
    pub level: PermissionLevel,
    pub granted_at: DateTime<Utc>,
    pub granted_by: UserId,
    /// Where a copied entry came from, when "apply to descendants" duplicated
    /// it down a storage tree. Empty for a direct grant.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inherited_from: Option<StorageNodeId>,
}

impl PermissionEntry {
    /// A directly granted entry.
    pub fn direct(
        principal: PrincipalRef,
        level: PermissionLevel,
        granted_by: UserId,
        now: DateTime<Utc>,
    ) -> Self {
        Self {
            principal,
            level,
            granted_at: now,
            granted_by,
            inherited_from: None,
        }
    }
}

/// A span of time. Stored in UTC and rendered in the browser's zone
/// (`design/05_non_functional.md` §3).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TimeRange {
    pub start_at: DateTime<Utc>,
    pub end_at: DateTime<Utc>,
    #[serde(default)]
    pub all_day: bool,
}

/// Day of the week used by weekly recurrences.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Weekday {
    Monday,
    Tuesday,
    Wednesday,
    Thursday,
    Friday,
    Saturday,
    Sunday,
}

/// How a recurrence stops.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RecurrenceEnd {
    /// Repeat a fixed number of times.
    Count,
    /// Repeat until a date.
    Until,
    /// Never stop; occurrences are computed only for the requested window
    /// (`design/09_runtime_spec.md` §5.1).
    Never,
}

/// How often an event repeats (`design/07_data_model.md` §2.5).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RecurrenceFrequency {
    Daily,
    Weekly,
    Monthly,
    Yearly,
}

/// The repetition rule of an event. Occurrences are never materialised; they
/// are derived per displayed window (`design/09_runtime_spec.md` §5.1).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecurrenceRule {
    pub frequency: RecurrenceFrequency,
    /// "every N periods"; at least 1.
    pub interval: u32,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub by_weekday: Vec<Weekday>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub by_monthday: Option<u32>,
    pub end_kind: RecurrenceEnd,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub count: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub until: Option<DateTime<Utc>>,
}

/// A secret held encrypted at rest and never decrypted back to the screen
/// (`design/05_non_functional.md` §6.1).
///
/// The plaintext is not part of this type: it holds ciphertext only, and
/// [`std::fmt::Debug`] is hand-written so it cannot leak into a log line.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct EncryptedSecret(String);

impl EncryptedSecret {
    /// Wrap already-encrypted material.
    pub fn from_ciphertext(ciphertext: impl Into<String>) -> Self {
        Self(ciphertext.into())
    }

    /// The stored ciphertext, for the decryption step only.
    pub fn ciphertext(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Debug for EncryptedSecret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("EncryptedSecret(********)")
    }
}

/// Protocol of a mail server connection.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MailProtocol {
    Imap,
    Pop3,
    Smtp,
}

/// Transport security of a mail server connection.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MailEncryption {
    None,
    SslTls,
    Starttls,
}

/// One end of a mail connection, incoming or outgoing
/// (`design/07_data_model.md` §2.6).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MailServerConfig {
    pub protocol: MailProtocol,
    pub host: String,
    pub port: u16,
    pub encryption: MailEncryption,
    pub username: String,
    pub password_enc: EncryptedSecret,
}

/// A file carried alongside a message or a mail
/// (`design/07_data_model.md` §2.7).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AttachmentRef {
    pub node: StorageNodeId,
    /// Name shown to the reader; unaffected by a later rename of the file.
    pub display_name: String,
    pub size: u64,
}

/// A time of day without a date, used by quiet hours and the backup schedule.
pub type ClockTime = NaiveTime;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edit_satisfies_view_but_not_the_other_way() {
        assert!(PermissionLevel::Edit.satisfies(PermissionLevel::View));
        assert!(PermissionLevel::Edit.satisfies(PermissionLevel::Edit));
        assert!(PermissionLevel::View.satisfies(PermissionLevel::View));
        assert!(!PermissionLevel::View.satisfies(PermissionLevel::Edit));
    }

    #[test]
    fn encrypted_secret_never_debug_prints_its_content() {
        let secret = EncryptedSecret::from_ciphertext("ciphertext-material");
        assert!(!format!("{secret:?}").contains("ciphertext-material"));
    }

    #[test]
    fn disabling_marks_the_record_inactive() {
        let now = Utc::now();
        let mut meta = Meta::created(ActorRef::System, now);
        assert!(meta.is_active());
        meta.disable(ActorRef::System, now);
        assert!(!meta.is_active());
        assert_eq!(meta.disabled_at, Some(now));
    }
}
