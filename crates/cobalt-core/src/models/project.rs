//! Projects and who takes part (`design/07_data_model.md` §12.1–§12.2).
//!
//! The unusual part of a project is that it carries a **price**. Everything
//! else about the shape follows from that: the two disclosure switches, the
//! refusal to cross organizations, and the rule that a project can never be
//! left without a manager — because nobody else may change the figure.

use chrono::NaiveDate;
use serde::{Deserialize, Serialize};

use crate::ids::{DepartmentId, OrganizationId, ProjectId, UserId};
use crate::models::common::Meta;

/// In what capacity somebody takes part.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProjectRole {
    /// Decides the price, the period and who else takes part.
    Manager,
    /// Works on it. Sees the price and period only when disclosed.
    Member,
}

/// One person's participation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectMember {
    pub user: UserId,
    pub role: ProjectRole,
}

/// A project (`design/07_data_model.md` §12.1).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Project {
    pub id: ProjectId,
    /// The tenant boundary. Fixed at creation.
    pub organization: OrganizationId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub department: Option<DepartmentId>,
    pub name: String,
    /// Monthly rate in yen. **Money** — see [`crate::authz::can_see_project_rate`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub monthly_rate: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub starts_on: Option<NaiveDate>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ends_on: Option<NaiveDate>,
    /// Whether members may see the rate. Off unless deliberately turned on.
    pub disclose_rate: bool,
    /// Whether members may see the period.
    pub disclose_period: bool,
    pub members: Vec<ProjectMember>,
    #[serde(flatten)]
    pub meta: Meta,
}

impl Project {
    /// How this person takes part, if they do at all.
    #[must_use]
    pub fn role_of(&self, user: &UserId) -> Option<ProjectRole> {
        self.members
            .iter()
            .find(|member| &member.user == user)
            .map(|member| member.role)
    }

    /// Whether anybody is left who can change the price.
    ///
    /// A project with no manager cannot be edited by anyone, and the rate and
    /// period would be stuck for good — the same reason an organization may
    /// not be emptied of members.
    #[must_use]
    pub fn has_manager(&self) -> bool {
        self.members
            .iter()
            .any(|member| member.role == ProjectRole::Manager)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::common::ActorRef;

    fn project(members: Vec<ProjectMember>) -> Project {
        Project {
            id: ProjectId::generate(),
            organization: OrganizationId::generate(),
            department: None,
            name: "基幹システム刷新".to_string(),
            monthly_rate: Some(1_200_000),
            starts_on: None,
            ends_on: None,
            disclose_rate: false,
            disclose_period: false,
            members,
            meta: Meta::created(ActorRef::System, chrono::Utc::now()),
        }
    }

    fn taking_part(user: UserId, role: ProjectRole) -> ProjectMember {
        ProjectMember { user, role }
    }

    #[test]
    fn a_role_is_found_only_for_someone_taking_part() {
        let manager = UserId::generate();
        let stranger = UserId::generate();
        let found = project(vec![taking_part(manager.clone(), ProjectRole::Manager)]);
        assert_eq!(found.role_of(&manager), Some(ProjectRole::Manager));
        assert_eq!(found.role_of(&stranger), None);
    }

    #[test]
    fn a_project_without_a_manager_is_recognised() {
        let member = UserId::generate();
        let orphaned = project(vec![taking_part(member, ProjectRole::Member)]);
        // 誰も単価を直せない状態。作らせてはいけない。
        assert!(!orphaned.has_manager());
    }

    #[test]
    fn one_manager_among_members_is_enough() {
        let kept = project(vec![
            taking_part(UserId::generate(), ProjectRole::Member),
            taking_part(UserId::generate(), ProjectRole::Manager),
            taking_part(UserId::generate(), ProjectRole::Member),
        ]);
        assert!(kept.has_manager());
    }
}
