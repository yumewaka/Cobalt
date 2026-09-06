//! Projects (`design/08_authz.md` §12, screens S-16).
//!
//! Two rules shape this module.
//!
//! **A project always has a manager.** Every write that could empty the role
//! goes through [`Db::set_project_members`], which refuses rather than leaving
//! a project nobody can edit — the rate and the period would be stuck for good.
//!
//! **A project that cannot be seen does not exist.** Fetching one the caller
//! takes no part in gives the same refusal as a missing one, so an identifier
//! cannot be used to find out whether a project is there
//! (`design/08_authz.md` §11).

use std::collections::HashSet;

use chrono::{NaiveDate, Utc};
use cobalt_core::authz::{can_manage_project, can_view_project, AuthContext};
use cobalt_core::ids::{DepartmentId, OrganizationId, ProjectId, UserId};
use cobalt_core::messages;
use cobalt_core::models::common::{ActorRef, Meta};
use cobalt_core::models::project::{Project, ProjectMember, ProjectRole};

use crate::error::{DbError, DbResult};
use crate::rows::{content_of, first_row_to_model, rows_to_models, SELECT_ID};
use crate::store::Db;

/// What a project is being created or changed to.
#[derive(Debug, Clone)]
pub struct ProjectDraft {
    pub name: String,
    pub department: Option<DepartmentId>,
    pub monthly_rate: Option<u64>,
    pub starts_on: Option<NaiveDate>,
    pub ends_on: Option<NaiveDate>,
    pub disclose_rate: bool,
    pub disclose_period: bool,
}

impl Db {
    /// The projects this person takes part in (S-16-1).
    ///
    /// # Errors
    /// Propagates a database failure.
    pub async fn list_projects(&self, context: &AuthContext) -> DbResult<Vec<Project>> {
        let rows: Vec<serde_json::Value> = self
            .inner
            .query(format!(
                "SELECT {SELECT_ID} FROM project ORDER BY created_at DESC"
            ))
            .await?
            .take(0)?;
        let all: Vec<Project> = rows_to_models(rows)?;
        Ok(all
            .into_iter()
            .filter(|project| project.meta.is_active() && can_view_project(context, project))
            .collect())
    }

    /// Fetch a project the caller takes part in.
    ///
    /// # Errors
    /// [`DbError::Domain`] with the same refusal whether the project is missing
    /// or merely out of reach.
    pub async fn require_visible_project(
        &self,
        context: &AuthContext,
        id: &ProjectId,
    ) -> DbResult<Project> {
        self.find_project(id)
            .await?
            .filter(|project| project.meta.is_active() && can_view_project(context, project))
            .ok_or_else(|| DbError::conflict(messages::FORBIDDEN))
    }

    /// Fetch a project the caller may change.
    ///
    /// # Errors
    /// [`DbError::Domain`] with the same refusal as an unreachable project, so
    /// a member cannot tell an unmanageable project from a missing one.
    pub async fn require_managed_project(
        &self,
        context: &AuthContext,
        id: &ProjectId,
    ) -> DbResult<Project> {
        let project = self.require_visible_project(context, id).await?;
        if !can_manage_project(context, &project) {
            return Err(DbError::conflict(messages::FORBIDDEN));
        }
        Ok(project)
    }

    /// Fetch by identifier without judging reachability.
    ///
    /// # Errors
    /// Propagates a database failure.
    pub async fn find_project(&self, id: &ProjectId) -> DbResult<Option<Project>> {
        let rows: Vec<serde_json::Value> = self
            .inner
            .query(format!(
                "SELECT {SELECT_ID} FROM type::record('project', $key)"
            ))
            .bind(("key", id.as_str().to_string()))
            .await?
            .take(0)?;
        first_row_to_model(rows)
    }

    /// Create a project (E-16-01).
    ///
    /// **The creator becomes its manager**, which is also what guarantees the
    /// project starts out with one.
    ///
    /// # Errors
    /// [`DbError::Domain`] when the draft is unacceptable; propagates a
    /// database failure.
    pub async fn create_project(
        &self,
        context: &AuthContext,
        organization: OrganizationId,
        draft: &ProjectDraft,
    ) -> DbResult<Project> {
        let name = cobalt_core::validation::validate_project_name(&draft.name)?;
        validate_period(draft.starts_on, draft.ends_on)?;
        if let Some(department) = &draft.department {
            self.require_department_of(&organization, department)
                .await?;
        }

        let now = Utc::now();
        let project = Project {
            id: ProjectId::generate(),
            organization,
            department: draft.department.clone(),
            name,
            monthly_rate: draft.monthly_rate,
            starts_on: draft.starts_on,
            ends_on: draft.ends_on,
            disclose_rate: draft.disclose_rate,
            disclose_period: draft.disclose_period,
            members: vec![ProjectMember {
                user: context.user.clone(),
                role: ProjectRole::Manager,
            }],
            meta: Meta::created(ActorRef::User(context.user.clone()), now),
        };
        self.save_project(&project).await?;
        Ok(project)
    }

    /// Change name, rate, period and disclosure (E-16-02).
    ///
    /// # Errors
    /// [`DbError::Domain`] when the caller does not manage the project, or the
    /// draft is unacceptable.
    pub async fn update_project(
        &self,
        context: &AuthContext,
        id: &ProjectId,
        draft: &ProjectDraft,
    ) -> DbResult<Project> {
        let mut project = self.require_managed_project(context, id).await?;
        let name = cobalt_core::validation::validate_project_name(&draft.name)?;
        validate_period(draft.starts_on, draft.ends_on)?;
        if let Some(department) = &draft.department {
            self.require_department_of(&project.organization, department)
                .await?;
        }

        project.name = name;
        project.department = draft.department.clone();
        project.monthly_rate = draft.monthly_rate;
        project.starts_on = draft.starts_on;
        project.ends_on = draft.ends_on;
        project.disclose_rate = draft.disclose_rate;
        project.disclose_period = draft.disclose_period;
        project
            .meta
            .touch(ActorRef::User(context.user.clone()), Utc::now());
        self.save_project(&project).await?;
        Ok(project)
    }

    /// Replace the members (E-16-03〜E-16-06).
    ///
    /// The whole set is given at once rather than added and removed one at a
    /// time: the rule that matters is about the set as a whole, and checking it
    /// per-operation would let an intermediate state be manager-less.
    ///
    /// # Errors
    /// [`DbError::Domain`] when the caller does not manage the project, when a
    /// member belongs to another organization, or when no manager would remain.
    pub async fn set_project_members(
        &self,
        context: &AuthContext,
        id: &ProjectId,
        members: Vec<ProjectMember>,
    ) -> DbResult<Project> {
        let mut project = self.require_managed_project(context, id).await?;
        if !members
            .iter()
            .any(|member| member.role == ProjectRole::Manager)
        {
            return Err(DbError::conflict(messages::PROJECT_NEEDS_MANAGER));
        }

        let mut seen = HashSet::new();
        for member in &members {
            // 同じ人が二度出てくると、役割がどちらか読めない。
            if !seen.insert(member.user.clone()) {
                return Err(DbError::conflict(messages::PROJECT_MEMBER_DUPLICATE));
            }
            // 越境しない（`design/08_authz.md` §12）。
            if !self
                .belongs_to_organization(&member.user, &project.organization)
                .await?
            {
                return Err(DbError::conflict(messages::PROJECT_MEMBER_OUTSIDE_ORG));
            }
        }

        project.members = members;
        project
            .meta
            .touch(ActorRef::User(context.user.clone()), Utc::now());
        self.save_project(&project).await?;
        Ok(project)
    }

    /// Disable a project (E-16-07).
    ///
    /// # Errors
    /// [`DbError::Domain`] when the caller does not manage it.
    pub async fn disable_project(&self, context: &AuthContext, id: &ProjectId) -> DbResult<()> {
        let mut project = self.require_managed_project(context, id).await?;
        project
            .meta
            .disable(ActorRef::User(context.user.clone()), Utc::now());
        self.save_project(&project).await
    }

    /// Whether a user has an active affiliation with the organization.
    async fn belongs_to_organization(
        &self,
        user: &UserId,
        organization: &OrganizationId,
    ) -> DbResult<bool> {
        let rows: Vec<serde_json::Value> = self
            .inner
            .query(
                "SELECT * FROM affiliation \
                 WHERE user = $user AND organization = $organization LIMIT 1",
            )
            .bind(("user", user.as_str().to_string()))
            .bind(("organization", organization.as_str().to_string()))
            .await?
            .take(0)?;
        Ok(!rows.is_empty())
    }

    /// Refuse a department that belongs to another organization.
    async fn require_department_of(
        &self,
        organization: &OrganizationId,
        department: &DepartmentId,
    ) -> DbResult<()> {
        match self.find_department(department).await? {
            Some(record) if &record.organization == organization => Ok(()),
            _ => Err(DbError::conflict(messages::PROJECT_DEPARTMENT_OUTSIDE_ORG)),
        }
    }

    async fn save_project(&self, project: &Project) -> DbResult<()> {
        self.inner
            .query("UPSERT type::record('project', $key) CONTENT $content")
            .bind(("key", project.id.as_str().to_string()))
            .bind(("content", content_of(project)?))
            .await?
            .check()?;
        Ok(())
    }
}

/// The end may not come before the beginning.
fn validate_period(starts_on: Option<NaiveDate>, ends_on: Option<NaiveDate>) -> DbResult<()> {
    if let (Some(from), Some(to)) = (starts_on, ends_on) {
        if to < from {
            return Err(DbError::conflict(messages::PERIOD_REVERSED));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn day(year: i32, month: u32, day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(year, month, day).expect("実在する日付")
    }

    #[test]
    fn a_period_may_be_open_at_either_end() {
        assert!(validate_period(None, None).is_ok());
        assert!(validate_period(Some(day(2026, 4, 1)), None).is_ok());
        assert!(validate_period(None, Some(day(2027, 3, 31))).is_ok());
    }

    #[test]
    fn a_period_may_not_run_backwards() {
        assert!(validate_period(Some(day(2027, 3, 31)), Some(day(2026, 4, 1))).is_err());
    }

    #[test]
    fn a_single_day_project_is_allowed() {
        let once = day(2026, 4, 1);
        assert!(validate_period(Some(once), Some(once)).is_ok());
    }
}
