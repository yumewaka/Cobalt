//! Credentials, SSO links and sessions
//! (`design/07_data_model.md` §3.6–§3.8).

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::ids::{OrganizationId, SessionId, UserId};
use crate::models::common::Meta;
use crate::models::notification::{Density, Theme, WeekStart};

/// A user's local password (`design/07_data_model.md` §3.6).
///
/// The hash is salted and one-way; cobalt never holds a recoverable password
/// (`design/05_non_functional.md` §6.1).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LocalCredential {
    pub user: UserId,
    pub password_hash: String,
    /// Set when a temporary password was issued: the user cannot reach any
    /// other screen until it is replaced (`design/screen_login.md` S-01-2).
    pub must_change: bool,
    pub failed_attempts: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub locked_until: Option<DateTime<Utc>>,
    pub password_updated_at: DateTime<Utc>,
    #[serde(flatten)]
    pub meta: Meta,
}

impl LocalCredential {
    /// Whether the account is locked out at `now`
    /// (`design/05_non_functional.md` §6.2).
    pub fn is_locked_at(&self, now: DateTime<Utc>) -> bool {
        self.locked_until.is_some_and(|until| until > now)
    }
}

/// The correspondence between an external identity and a cobalt user
/// (`design/07_data_model.md` §3.7).
///
/// Authenticating through SSO never creates a user: a subject with no link and
/// no matching user is refused (`design/01_requirements.md` §4).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SsoLink {
    pub user: UserId,
    /// Unique within the issuer.
    pub subject: String,
    pub issuer: String,
    pub linked_at: DateTime<Utc>,
    #[serde(flatten)]
    pub meta: Meta,
}

/// How the session was established.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AuthMethod {
    Local,
    Sso,
}

/// A login, persisted so it survives a restart
/// (`design/07_data_model.md` §3.8). Sessions are deleted outright rather than
/// disabled.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Session {
    pub id: SessionId,
    pub user: UserId,
    pub issued_at: DateTime<Utc>,
    pub expires_at: DateTime<Utc>,
    /// 「ログイン状態を保持する」 was ticked, so the session lives for the long
    /// period instead of the ordinary one.
    pub persistent: bool,
    pub auth_method: AuthMethod,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_label: Option<String>,
    pub last_seen_at: DateTime<Utc>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remote_addr: Option<String>,
}

impl Session {
    /// Whether the session is still usable at `now`.
    pub fn is_valid_at(&self, now: DateTime<Utc>) -> bool {
        self.expires_at > now
    }
}

/// What the UI needs about the signed-in user on every screen: identity, the
/// affiliations that drive the navigation bar, and the two privilege flags of
/// `design/screen_common.md` §1.1.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CurrentUser {
    pub user_id: UserId,
    pub display_name: String,
    pub email: String,
    /// The organizations the user is affiliated with, primary one first.
    pub organizations: Vec<OrganizationSummary>,
    /// Member of the 「管理者」 organization: system settings (S-14) and the
    /// audit log (S-15) become reachable.
    pub is_system_admin: bool,
    /// Holds administrative authority somewhere, so the 管理 (👥) entry is
    /// drawn.
    pub has_admin_scope: bool,
    /// A temporary password is in force; only S-01-2 may be shown.
    pub must_change_password: bool,
    pub auth_method: AuthMethod,
    /// Display preferences (S-13-5), carried here so the shell can apply the
    /// theme and the calendar its first day without a second read.
    #[serde(default)]
    pub theme: Theme,
    #[serde(default)]
    pub density: Density,
    #[serde(default)]
    pub week_start: WeekStart,
}

/// An organization as referenced from the current user.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OrganizationSummary {
    pub id: OrganizationId,
    pub name: String,
    pub is_system_admin_org: bool,
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Duration;

    #[test]
    fn a_lock_in_the_past_no_longer_holds() {
        let now = Utc::now();
        let credential = LocalCredential {
            user: UserId::generate(),
            password_hash: "hash".into(),
            must_change: false,
            failed_attempts: 5,
            locked_until: Some(now - Duration::minutes(1)),
            password_updated_at: now,
            meta: Meta::created(crate::models::common::ActorRef::System, now),
        };
        assert!(!credential.is_locked_at(now));
    }
}
