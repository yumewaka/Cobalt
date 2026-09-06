//! Issue tickets (`design/08_authz.md` §13, screens S-17).
//!
//! An issue has no permission of its own. **Reaching the project is the whole
//! of reaching the issue**, so every method here starts by fetching the
//! project through `require_visible_project` — which already refuses in a way
//! that does not say whether the thing exists.
//!
//! Deletion is the one act that is divided (author or manager, §13). Editing
//! is not: tickets are passed between the people doing the work.

use chrono::{NaiveDate, Utc};
use cobalt_core::authz::{can_delete_issue, AuthContext};
use cobalt_core::ids::{IssueId, ProjectId, StorageNodeId, UserId};
use cobalt_core::messages;
use cobalt_core::models::common::{ActorRef, Meta};
use cobalt_core::models::issue::{Issue, IssueStatus};

use crate::error::{DbError, DbResult};
use crate::rows::{content_of, first_row_to_model, rows_to_models, SELECT_ID};
use crate::store::Db;

/// What an issue is being created or changed to.
#[derive(Debug, Clone)]
pub struct IssueDraft {
    pub title: String,
    pub body: String,
    pub starts_on: Option<NaiveDate>,
    pub due_on: Option<NaiveDate>,
    pub finished_on: Option<NaiveDate>,
    pub primary_assignee: UserId,
    pub assignees: Vec<UserId>,
    pub progress: u8,
    pub status: IssueStatus,
}

impl Db {
    /// The issues of one project (S-17-1).
    ///
    /// # Errors
    /// [`DbError::Domain`] when the project is out of reach.
    pub async fn list_issues(
        &self,
        context: &AuthContext,
        project: &ProjectId,
    ) -> DbResult<Vec<Issue>> {
        self.require_visible_project(context, project).await?;
        let rows: Vec<serde_json::Value> = self
            .inner
            .query(format!(
                "SELECT {SELECT_ID} FROM issue WHERE project = $project \
                 ORDER BY created_at DESC"
            ))
            .bind(("project", project.as_str().to_string()))
            .await?
            .take(0)?;
        let all: Vec<Issue> = rows_to_models(rows)?;
        Ok(all
            .into_iter()
            .filter(|issue| issue.meta.is_active())
            .collect())
    }

    /// One issue the caller may reach.
    ///
    /// # Errors
    /// [`DbError::Domain`] with the same refusal whether the issue is missing,
    /// disabled, or belongs to a project the caller takes no part in.
    pub async fn require_visible_issue(
        &self,
        context: &AuthContext,
        id: &IssueId,
    ) -> DbResult<Issue> {
        let issue = self
            .find_issue(id)
            .await?
            .filter(|issue| issue.meta.is_active())
            .ok_or_else(|| DbError::conflict(messages::FORBIDDEN))?;
        // 到達可否はプロジェクト側で決まる（§13）。
        self.require_visible_project(context, &issue.project)
            .await?;
        Ok(issue)
    }

    /// Fetch by identifier without judging reachability.
    ///
    /// # Errors
    /// Propagates a database failure.
    pub async fn find_issue(&self, id: &IssueId) -> DbResult<Option<Issue>> {
        let rows: Vec<serde_json::Value> = self
            .inner
            .query(format!(
                "SELECT {SELECT_ID} FROM type::record('issue', $key)"
            ))
            .bind(("key", id.as_str().to_string()))
            .await?
            .take(0)?;
        first_row_to_model(rows)
    }

    /// Issue a ticket (E-17-01).
    ///
    /// # Errors
    /// [`DbError::Domain`] when the project is out of reach, or the draft names
    /// somebody who does not take part in it.
    pub async fn create_issue(
        &self,
        context: &AuthContext,
        project: &ProjectId,
        draft: &IssueDraft,
    ) -> DbResult<Issue> {
        let record = self.require_visible_project(context, project).await?;
        let title = cobalt_core::validation::validate_issue_title(&draft.title)?;
        validate_draft(draft)?;
        // 担当はプロジェクトの参加者に限る。外の人に持たせても手が出せない。
        for user in std::iter::once(&draft.primary_assignee).chain(draft.assignees.iter()) {
            if record.role_of(user).is_none() {
                return Err(DbError::conflict(messages::ISSUE_ASSIGNEE_OUTSIDE_PROJECT));
            }
        }

        let now = Utc::now();
        let issue = Issue {
            id: IssueId::generate(),
            project: project.clone(),
            title,
            body: draft.body.clone(),
            starts_on: draft.starts_on,
            due_on: draft.due_on,
            finished_on: draft.finished_on,
            primary_assignee: draft.primary_assignee.clone(),
            assignees: draft.assignees.clone(),
            progress: draft.progress,
            status: draft.status,
            attachments: Vec::new(),
            meta: Meta::created(ActorRef::User(context.user.clone()), now),
        };
        self.save_issue(&issue).await?;
        Ok(issue)
    }

    /// Change a ticket (E-17-02).
    ///
    /// Returns the issue as it was **before** the change alongside the new one,
    /// so the caller can tell who has just been added or dropped — the notices
    /// go to the assignees *after* the change (`design/08_notification.md` §8).
    ///
    /// # Errors
    /// [`DbError::Domain`] when the issue is out of reach or the draft is bad.
    pub async fn update_issue(
        &self,
        context: &AuthContext,
        id: &IssueId,
        draft: &IssueDraft,
    ) -> DbResult<(Issue, Issue)> {
        let before = self.require_visible_issue(context, id).await?;
        let project = self
            .require_visible_project(context, &before.project)
            .await?;
        let title = cobalt_core::validation::validate_issue_title(&draft.title)?;
        validate_draft(draft)?;
        for user in std::iter::once(&draft.primary_assignee).chain(draft.assignees.iter()) {
            if project.role_of(user).is_none() {
                return Err(DbError::conflict(messages::ISSUE_ASSIGNEE_OUTSIDE_PROJECT));
            }
        }

        let mut after = before.clone();
        after.title = title;
        after.body = draft.body.clone();
        after.starts_on = draft.starts_on;
        after.due_on = draft.due_on;
        after.primary_assignee = draft.primary_assignee.clone();
        after.assignees = draft.assignees.clone();
        after.progress = draft.progress;
        after.status = draft.status;
        after.finished_on = draft.finished_on;
        // 終了にしたのに終了日が無ければ当日を補う（E-17-04）。
        if draft.status.is_finished() && after.finished_on.is_none() {
            after.finished_on = Some(Utc::now().date_naive());
        }
        after
            .meta
            .touch(ActorRef::User(context.user.clone()), Utc::now());
        self.save_issue(&after).await?;
        Ok((before, after))
    }

    /// Remove a ticket (E-17-07).
    ///
    /// # Errors
    /// [`DbError::Domain`] unless the caller wrote it or manages the project.
    pub async fn disable_issue(&self, context: &AuthContext, id: &IssueId) -> DbResult<()> {
        let mut issue = self.require_visible_issue(context, id).await?;
        let project = self
            .require_visible_project(context, &issue.project)
            .await?;
        if !can_delete_issue(context, &project, &issue) {
            return Err(DbError::conflict(messages::FORBIDDEN));
        }
        issue
            .meta
            .disable(ActorRef::User(context.user.clone()), Utc::now());
        self.save_issue(&issue).await
    }

    /// Attach a file to a ticket (E-17-05).
    ///
    /// # Errors
    /// [`DbError::Domain`] when the issue is out of reach or the file cannot be
    /// stored.
    pub async fn attach_to_issue(
        &self,
        context: &AuthContext,
        id: &IssueId,
        node: StorageNodeId,
    ) -> DbResult<()> {
        let mut issue = self.require_visible_issue(context, id).await?;
        issue.attachments.push(node);
        issue
            .meta
            .touch(ActorRef::User(context.user.clone()), Utc::now());
        self.save_issue(&issue).await
    }

    /// Tickets due on one day, for the notices (`design/09_runtime_spec.md` §7).
    ///
    /// Finished ones are left out here rather than at the notice, so no caller
    /// has to remember the rule.
    ///
    /// # Errors
    /// Propagates a database failure.
    pub async fn issues_due_on(&self, day: NaiveDate) -> DbResult<Vec<Issue>> {
        let rows: Vec<serde_json::Value> = self
            .inner
            .query(format!("SELECT {SELECT_ID} FROM issue WHERE due_on = $day"))
            .bind(("day", day.to_string()))
            .await?
            .take(0)?;
        let all: Vec<Issue> = rows_to_models(rows)?;
        Ok(all
            .into_iter()
            .filter(|issue| issue.meta.is_active() && !issue.status.is_finished())
            .collect())
    }

    async fn save_issue(&self, issue: &Issue) -> DbResult<()> {
        self.inner
            .query("UPSERT type::record('issue', $key) CONTENT $content")
            .bind(("key", issue.id.as_str().to_string()))
            .bind(("content", content_of(issue)?))
            .await?
            .check()?;
        Ok(())
    }
}

/// Check what does not need the database.
fn validate_draft(draft: &IssueDraft) -> DbResult<()> {
    if draft.progress > 100 {
        return Err(DbError::conflict(messages::ISSUE_PROGRESS_RANGE));
    }
    if let (Some(from), Some(to)) = (draft.starts_on, draft.due_on) {
        if to < from {
            return Err(DbError::conflict(messages::ISSUE_DUE_BEFORE_START));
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

    fn draft() -> IssueDraft {
        IssueDraft {
            title: "認証まわりの設計見直し".to_string(),
            body: String::new(),
            starts_on: None,
            due_on: None,
            finished_on: None,
            primary_assignee: UserId::generate(),
            assignees: Vec::new(),
            progress: 0,
            status: IssueStatus::Open,
        }
    }

    #[test]
    fn progress_is_a_percentage() {
        let mut at_limit = draft();
        at_limit.progress = 100;
        assert!(validate_draft(&at_limit).is_ok());

        let mut beyond = draft();
        beyond.progress = 101;
        assert!(validate_draft(&beyond).is_err());
    }

    #[test]
    fn a_deadline_may_not_precede_the_start() {
        let mut backwards = draft();
        backwards.starts_on = Some(day(2026, 8, 20));
        backwards.due_on = Some(day(2026, 8, 18));
        assert!(validate_draft(&backwards).is_err());

        let mut same_day = draft();
        same_day.starts_on = Some(day(2026, 8, 18));
        same_day.due_on = Some(day(2026, 8, 18));
        // 当日中に終える課題はありうる。
        assert!(validate_draft(&same_day).is_ok());
    }

    #[test]
    fn either_date_may_be_absent() {
        let mut only_due = draft();
        only_due.due_on = Some(day(2026, 8, 18));
        assert!(validate_draft(&only_due).is_ok());
        assert!(validate_draft(&draft()).is_ok());
    }
}
