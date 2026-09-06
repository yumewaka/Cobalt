//! System-wide settings, backup generations and the audit log
//! (`design/07_data_model.md` §9.4–§9.6).

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::ids::{AuditLogId, BackupGenerationId, UserId};
use crate::models::common::{ClockTime, EncryptedSecret, MailServerConfig, Meta};

/// Which character classes a password must contain
/// (`design/05_non_functional.md` §6.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct PasswordRequirements {
    pub uppercase: bool,
    pub lowercase: bool,
    pub digit: bool,
    pub symbol: bool,
}

impl Default for PasswordRequirements {
    /// Upper case, lower case and a digit, per the default policy.
    fn default() -> Self {
        Self {
            uppercase: true,
            lowercase: true,
            digit: true,
            symbol: false,
        }
    }
}

impl PasswordRequirements {
    /// The requirement list as one phrase, for the policy message.
    pub fn describe(&self) -> String {
        let mut parts = Vec::new();
        if self.uppercase {
            parts.push("英大文字");
        }
        if self.lowercase {
            parts.push("英小文字");
        }
        if self.digit {
            parts.push("数字");
        }
        if self.symbol {
            parts.push("記号");
        }
        parts.join("・")
    }
}

/// Which key to match an SSO subject against
/// (`design/07_data_model.md` §3.7).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SsoMatchKey {
    Email,
    UserId,
    ExternalId,
}

/// What a backup covers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BackupTarget {
    Database,
    Storage,
}

/// How long each class of audit record is kept, in days
/// (`design/05_non_functional.md` §6.5).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuditRetentionDays {
    /// Login, administrative operations, permission changes, system settings.
    pub administrative: u32,
    /// File operations, including downloads.
    pub file: u32,
    /// Backup and restore.
    pub backup: u32,
}

impl Default for AuditRetentionDays {
    fn default() -> Self {
        Self {
            administrative: 365 * 3,
            file: 365,
            backup: 365 * 3,
        }
    }
}

/// One address at which the relay answers (`design/09_runtime_spec.md` §6.4).
///
/// A struct rather than a bare string: priority or region can be added later
/// without breaking rows that are already stored.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TurnEndpoint {
    /// `turn:` or `turns:`, e.g. `turn:turn.example.jp:3478?transport=udp`.
    pub url: String,
}

/// The single system-wide settings record (`design/07_data_model.md` §9.4).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SystemSetting {
    /// Absolute, writable path that the web storage tree lives under. Empty
    /// until the initial setup completes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub storage_root_path: Option<String>,
    pub max_file_size_gb: u32,
    /// 0 means unlimited.
    pub default_org_quota_gb: u32,

    pub sso_enabled: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sso_issuer_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sso_client_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sso_client_secret_enc: Option<EncryptedSecret>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sso_match_key: Option<SsoMatchKey>,

    pub password_min_length: usize,
    pub password_require: PasswordRequirements,
    pub session_hours: u32,
    pub session_persistent_days: u32,
    pub login_attempt_limit: u32,
    pub login_lock_minutes: u32,

    /// System-wide sender used for notification mail.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub smtp: Option<MailServerConfig>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub smtp_from_address: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub push_keys_enc: Option<EncryptedSecret>,

    /// Where the meeting media relay (an SFU) can be reached.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub media_server_url: Option<String>,
    /// Names which key signed a join token, so the media server can look the
    /// secret up (`design/09_runtime_spec.md` §6.3). Not a secret itself, and
    /// therefore stored in the clear — but it has to match what the media
    /// server was configured with, or every token is refused.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub media_server_api_key: Option<String>,
    /// Signs join tokens and verifies the notifications the media server sends
    /// back (`design/09_runtime_spec.md` §6.2, §6.3).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub media_server_secret_enc: Option<EncryptedSecret>,

    /// Where media can be relayed when a participant cannot reach the SFU
    /// directly (`design/09_runtime_spec.md` §6.4).
    ///
    /// A list even for one relay: a single server is reached over UDP, TCP and
    /// TLS, which is three URLs. Growing to several servers is then a matter of
    /// adding rows rather than changing the shape.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub turn_endpoints: Vec<TurnEndpoint>,
    /// Kept apart from `media_server_secret_enc` so the relay can move to its
    /// own host without rotating both.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn_secret_enc: Option<EncryptedSecret>,
    /// How long an issued join token and relay credential stay valid.
    /// `None` means the default of 4 hours.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub media_credential_ttl_hours: Option<u32>,
    pub recording_enabled: bool,
    /// Where the recorder is told to write, **as the media server sees it**
    /// (`design/09_runtime_spec.md` §6.5).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recording_egress_path: Option<String>,
    /// The same directory **as cobalt sees it**. Often identical, but not when
    /// the recorder runs in a container with its own mount points — and a
    /// single field would quietly hide that.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recording_exchange_path: Option<String>,
    /// 0 means recordings are kept indefinitely.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recording_retention_days: Option<u32>,

    /// Must not sit under `storage_root_path`
    /// (`design/05_non_functional.md` §8).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub backup_path: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub backup_targets: Vec<BackupTarget>,
    pub backup_schedule_enabled: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub backup_time: Option<ClockTime>,
    pub backup_keep_generations: u32,

    pub audit_retention_days: AuditRetentionDays,
    /// Turns true once the storage root has been set
    /// (`design/09_runtime_spec.md` §1.2).
    pub setup_completed: bool,

    #[serde(flatten)]
    pub meta: Meta,
}

impl SystemSetting {
    /// The defaults of `design/05_non_functional.md` §6.2 and §7, used for the
    /// record created on the very first start.
    pub fn defaults(meta: Meta) -> Self {
        Self {
            storage_root_path: None,
            max_file_size_gb: 2,
            default_org_quota_gb: 500,
            sso_enabled: false,
            sso_issuer_url: None,
            sso_client_id: None,
            sso_client_secret_enc: None,
            sso_match_key: None,
            password_min_length: 12,
            password_require: PasswordRequirements::default(),
            session_hours: 8,
            session_persistent_days: 30,
            login_attempt_limit: 5,
            login_lock_minutes: 15,
            smtp: None,
            smtp_from_address: None,
            push_keys_enc: None,
            media_server_url: None,
            media_server_api_key: None,
            turn_endpoints: Vec::new(),
            turn_secret_enc: None,
            media_credential_ttl_hours: None,
            media_server_secret_enc: None,
            recording_enabled: true,
            recording_egress_path: None,
            recording_exchange_path: None,
            recording_retention_days: None,
            backup_path: None,
            backup_targets: Vec::new(),
            backup_schedule_enabled: false,
            backup_time: None,
            backup_keep_generations: 7,
            audit_retention_days: AuditRetentionDays::default(),
            setup_completed: false,
            meta,
        }
    }
}

/// How a backup run ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BackupStatus {
    Running,
    Succeeded,
    Failed,
}

/// What started a backup run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BackupTrigger {
    Manual,
    Scheduled,
}

/// One backup run (`design/07_data_model.md` §9.5).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackupGeneration {
    pub id: BackupGenerationId,
    /// Unique, e.g. `2026-08-08_020000`.
    pub label: String,
    pub targets: Vec<BackupTarget>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size_bytes: Option<u64>,
    pub started_at: DateTime<Utc>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub finished_at: Option<DateTime<Utc>>,
    pub status: BackupStatus,
    pub trigger: BackupTrigger,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error_message: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    #[serde(flatten)]
    pub meta: Meta,
}

/// Which area an audit record belongs to (`design/screen_audit.md` §3).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AuditCategory {
    Login,
    Organization,
    Department,
    User,
    Permission,
    File,
    SystemSetting,
    Backup,
}

impl AuditCategory {
    /// The retention class this category falls under
    /// (`design/05_non_functional.md` §6.5).
    pub fn retention_days(self, retention: &AuditRetentionDays) -> u32 {
        match self {
            Self::File => retention.file,
            Self::Backup => retention.backup,
            _ => retention.administrative,
        }
    }
}

/// Whether the recorded operation succeeded.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AuditResult {
    Success,
    Failure,
}

/// One append-only audit record (`design/07_data_model.md` §9.6).
///
/// It carries neither `updated_*` nor `disabled_*`: nothing may change a
/// record once written, and only the retention job removes one. Message
/// bodies, mail bodies, file contents and secrets are never recorded
/// (`design/05_non_functional.md` §6.5).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuditLog {
    pub id: AuditLogId,
    pub occurred_at: DateTime<Utc>,
    /// Absent when the actor could not be identified, as with a failed login.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub actor: Option<UserId>,
    /// The actor's name as it stood when the record was written, so a later
    /// rename or deletion does not rewrite history.
    pub actor_label: String,
    pub category: AuditCategory,
    /// `create` / `update` / `disable` / `download` / `restore` / …
    pub action: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_kind: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_label: Option<String>,
    pub result: AuditResult,
    /// Before/after values, with secrets masked.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remote_addr: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_default_requirement_phrase_matches_the_login_screen() {
        assert_eq!(
            PasswordRequirements::default().describe(),
            "英大文字・英小文字・数字"
        );
    }

    #[test]
    fn file_records_are_kept_for_a_year_and_the_rest_for_three() {
        let retention = AuditRetentionDays::default();
        assert_eq!(AuditCategory::File.retention_days(&retention), 365);
        assert_eq!(AuditCategory::Login.retention_days(&retention), 1095);
        assert_eq!(AuditCategory::Backup.retention_days(&retention), 1095);
    }
}
