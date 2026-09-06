//! The foundation every other feature stands on: organizations, departments,
//! users, affiliations and administrative grants
//! (`design/07_data_model.md` §3.1–§3.5).

use serde::{Deserialize, Serialize};

use crate::ids::{AdminGrantId, AffiliationId, DepartmentId, OrganizationId, UserId};
use crate::models::common::{Meta, PrincipalRef};

/// A tenant boundary. Ordinary searches never cross one
/// (`design/01_requirements.md` §7, confirmed 2026-08-08).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Organization {
    pub id: OrganizationId,
    /// 1–100 characters, unique, and usable as a directory name — it becomes
    /// the organization's directory under the storage root.
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mailing_list: Option<String>,
    /// Marks the fixed 「管理者」 organization. Exactly one record carries
    /// `true` and the flag never changes.
    pub is_system_admin_org: bool,
    /// 0 means unlimited; absent means the system default applies.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub storage_quota_bytes: Option<u64>,
    #[serde(flatten)]
    pub meta: Meta,
    /// The 36協定 settings (`design/07_data_model.md` §12.7).
    ///
    /// One field rather than four: they are read together, defaulted together
    /// and shown together, and a struct literal that has to name all four
    /// invites three of them to be forgotten.
    #[serde(default)]
    pub working_hours: WorkingHours,
}

/// A unit inside an organization. Departments nest arbitrarily deep
/// (`design/07_data_model.md` §3.2).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Department {
    pub id: DepartmentId,
    /// Fixed at creation (`design/07_data_model.md` §10.1).
    pub organization: OrganizationId,
    /// 1–100 characters, unique among the direct children of `parent`.
    pub name: String,
    /// Empty means the department sits directly under the organization.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<DepartmentId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mailing_list: Option<String>,
    /// Free text such as an internal department number, up to 200 characters.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub extra_info: Option<String>,
    #[serde(flatten)]
    pub meta: Meta,
}

/// A person who uses cobalt (`design/07_data_model.md` §3.3).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct User {
    pub id: UserId,
    pub family_name: String,
    pub given_name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// Unique across all users; also the address notification mail goes to.
    pub email: String,
    /// Free text such as an employee number, up to 200 characters.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub extra_info: Option<String>,
    /// Display time zone; the browser's zone is used when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub locale_timezone: Option<String>,
    #[serde(flatten)]
    pub meta: Meta,
}

impl User {
    /// 「姓 名」 as shown throughout the UI.
    pub fn display_name(&self) -> String {
        format!("{} {}", self.family_name, self.given_name)
    }

    /// The display name, with 「（削除済み）」 appended once the user has been
    /// disabled (`design/screen_common.md` §7).
    pub fn display_name_with_state(&self) -> String {
        if self.meta.disabled {
            format!("{}{}", self.display_name(), crate::messages::DELETED_SUFFIX)
        } else {
            self.display_name()
        }
    }
}

/// The link between a user and an organization, optionally narrowed to a
/// department (`design/07_data_model.md` §3.4).
///
/// A user must always keep at least one active affiliation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Affiliation {
    pub id: AffiliationId,
    pub user: UserId,
    pub organization: OrganizationId,
    /// Empty means the user sits directly under the organization.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub department: Option<DepartmentId>,
    /// At most one per user; decides where the personal storage area is made.
    pub is_primary: bool,
    #[serde(flatten)]
    pub meta: Meta,
}

/// A holder's administrative reach over a department subtree
/// (`design/07_data_model.md` §3.5).
///
/// A grant whose holder is a department applies to everyone affiliated with
/// that department, and stops applying as soon as they leave.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AdminGrant {
    pub id: AdminGrantId,
    /// `kind` is `user` or `department` — never `organization`.
    pub holder: PrincipalRef,
    pub target_department: DepartmentId,
    /// Whether the departments below `target_department` are covered too.
    pub include_descendants: bool,
    #[serde(flatten)]
    pub meta: Meta,
}

/// What an organization counts as ordinary hours (`design/07_data_model.md` §12.7).
///
/// The ceilings do **not** refuse anything. Exceeding them raises a warning and
/// a notice (`design/09_runtime_spec.md` §12.4) — hours that were worked and
/// cannot be recorded are the greater danger.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkingHours {
    pub standard_daily_minutes: u32,
    pub standard_weekly_minutes: u32,
    /// A day's ceiling, when the organization sets one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_daily_overtime_minutes: Option<u32>,
    /// Whether the special clause was signed. Changes what is said past 45
    /// hours, because a number alone does not say whether it breaks the
    /// agreement.
    #[serde(default)]
    pub special_clause: bool,
}

impl Default for WorkingHours {
    /// 8 hours a day, 40 a week (`design/07_data_model.md` §12.7).
    fn default() -> Self {
        Self {
            standard_daily_minutes: 8 * 60,
            standard_weekly_minutes: 40 * 60,
            max_daily_overtime_minutes: None,
            special_clause: false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::common::ActorRef;
    use chrono::Utc;

    fn sample_user(disabled: bool) -> User {
        let now = Utc::now();
        let mut meta = Meta::created(ActorRef::System, now);
        if disabled {
            meta.disable(ActorRef::System, now);
        }
        User {
            id: UserId::generate(),
            family_name: "佐藤".into(),
            given_name: "花子".into(),
            title: None,
            email: "sato@example.jp".into(),
            extra_info: None,
            locale_timezone: None,
            meta,
        }
    }

    #[test]
    fn display_name_joins_family_and_given_name() {
        assert_eq!(sample_user(false).display_name(), "佐藤 花子");
    }

    #[test]
    fn a_disabled_user_is_shown_with_the_deleted_suffix() {
        assert_eq!(
            sample_user(true).display_name_with_state(),
            "佐藤 花子（削除済み）"
        );
    }
}
