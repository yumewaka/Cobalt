//! 課題管理（F-91, screens S-17）.
//!
//! The notices are the delicate part. On a change they go to the assignees
//! **after** it, not before: telling somebody they have been taken off a
//! ticket serves nobody, and the person who has just been given it is exactly
//! who needs to hear (`design/08_notification.md` §8).

use leptos::prelude::*;

use crate::server_fns::views::{IssueDetailView, IssueEdit, IssueRowView};

/// The issues of one project (S-17-1).
#[server(ListIssues, "/api")]
pub async fn list_issues(project_id: String) -> Result<Vec<IssueRowView>, ServerFnError> {
    use crate::server_fns::guard::{require_context, state};
    use crate::server_fns::support::{actor_label, parse_id, to_server_error};
    use cobalt_core::ids::ProjectId;

    let context = require_context().await?;
    let app = state();
    let project = parse_id(&project_id, ProjectId::parse)?;
    let issues = app
        .db
        .list_issues(&context, &project)
        .await
        .map_err(to_server_error)?;

    let today = chrono::Utc::now().date_naive();
    let mut rows = Vec::new();
    for issue in issues {
        rows.push(IssueRowView {
            overdue: issue.is_overdue(today),
            mine: issue.interested().contains(&context.user),
            issue_id: issue.id.as_str().to_string(),
            title: issue.title.clone(),
            status: issue.status.as_wire().to_string(),
            progress: issue.progress,
            due_on: issue.due_on.map(|day| day.to_string()).unwrap_or_default(),
            primary_assignee: actor_label(&app.db, &issue.primary_assignee).await?,
        });
    }
    Ok(rows)
}

/// One issue (S-17-2).
#[server(GetIssue, "/api")]
pub async fn get_issue(issue_id: String) -> Result<IssueDetailView, ServerFnError> {
    use crate::server_fns::guard::{require_context, state};
    use crate::server_fns::support::{actor_label, parse_id, to_server_error};
    use cobalt_core::authz::can_delete_issue;
    use cobalt_core::ids::IssueId;

    let context = require_context().await?;
    let app = state();
    let id = parse_id(&issue_id, IssueId::parse)?;
    let issue = app
        .db
        .require_visible_issue(&context, &id)
        .await
        .map_err(to_server_error)?;
    let project = app
        .db
        .require_visible_project(&context, &issue.project)
        .await
        .map_err(to_server_error)?;

    let mut assignees = Vec::new();
    for user in &issue.assignees {
        assignees.push((user.as_str().to_string(), actor_label(&app.db, user).await?));
    }
    // 消された実体は載せない（参照元は壊さない：07 §14）。
    let mut attachments = Vec::new();
    for node in &issue.attachments {
        if let Ok(Some(record)) = app.db.find_storage_node(node).await {
            if record.meta.is_active() {
                attachments.push((record.id.as_str().to_string(), record.name.clone()));
            }
        }
    }

    Ok(IssueDetailView {
        issue_id: issue.id.as_str().to_string(),
        project_id: issue.project.as_str().to_string(),
        project_name: project.name.clone(),
        title: issue.title.clone(),
        body: issue.body.clone(),
        body_html: cobalt_core::markdown::to_safe_html(&issue.body),
        starts_on: issue.starts_on.map(|d| d.to_string()).unwrap_or_default(),
        due_on: issue.due_on.map(|d| d.to_string()).unwrap_or_default(),
        finished_on: issue.finished_on.map(|d| d.to_string()).unwrap_or_default(),
        primary_assignee_id: issue.primary_assignee.as_str().to_string(),
        primary_assignee: actor_label(&app.db, &issue.primary_assignee).await?,
        assignees,
        progress: issue.progress,
        status: issue.status.as_wire().to_string(),
        overdue: issue.is_overdue(chrono::Utc::now().date_naive()),
        // 消せるかどうかは画面の飾りではなく、サーバの判定をそのまま渡す。
        can_delete: can_delete_issue(&context, &project, &issue),
        attachments,
    })
}

/// Issue or change a ticket (E-17-01, E-17-02).
#[server(SaveIssue, "/api")]
pub async fn save_issue(edit: IssueEdit) -> Result<String, ServerFnError> {
    use crate::server_fns::guard::{require_context, state};
    use crate::server_fns::support::{parse_id, to_server_error};
    use cobalt_core::ids::{IssueId, ProjectId, UserId};
    use cobalt_core::models::issue::IssueStatus;
    use cobalt_db::IssueDraft;

    let context = require_context().await?;
    let app = state();

    let mut assignees = Vec::new();
    for raw in edit
        .assignees
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        assignees.push(parse_id(raw, UserId::parse)?);
    }

    let draft = IssueDraft {
        title: edit.title,
        body: edit.body,
        starts_on: parse_day(&edit.starts_on)?,
        due_on: parse_day(&edit.due_on)?,
        finished_on: parse_day(&edit.finished_on)?,
        // **何を直せばよいかを言う。** 空のまま解析すると
        // 「IDの形式が正しくありません」となり、選び忘れだと分からない。
        primary_assignee: {
            if edit.primary_assignee.trim().is_empty() {
                return Err(ServerFnError::new("主担当を選んでください"));
            }
            parse_id(&edit.primary_assignee, UserId::parse)?
        },
        assignees,
        progress: edit
            .progress
            .parse::<u8>()
            .map_err(|_| ServerFnError::new(cobalt_core::messages::ISSUE_PROGRESS_RANGE))?,
        status: IssueStatus::from_wire(&edit.status),
    };

    if edit.issue_id.trim().is_empty() {
        if edit.project_id.trim().is_empty() {
            return Err(ServerFnError::new("プロジェクトを選んでください"));
        }
        let project = parse_id(&edit.project_id, ProjectId::parse)?;
        let issue = app
            .db
            .create_issue(&context, &project, &draft)
            .await
            .map_err(to_server_error)?;
        // 発行者自身には送らない（08_notification §1）。
        notify(&app.db, &issue, &context.user, true).await;
        Ok(issue.id.as_str().to_string())
    } else {
        let id = parse_id(&edit.issue_id, IssueId::parse)?;
        let (_, after) = app
            .db
            .update_issue(&context, &id, &draft)
            .await
            .map_err(to_server_error)?;
        // 宛先は更新後の担当者。外れた相手には送らない。
        notify(&app.db, &after, &context.user, false).await;
        Ok(after.id.as_str().to_string())
    }
}

/// Remove a ticket (E-17-07).
#[server(DeleteIssue, "/api")]
pub async fn delete_issue(issue_id: String) -> Result<(), ServerFnError> {
    use crate::server_fns::guard::{require_context, state};
    use crate::server_fns::support::{parse_id, to_server_error};
    use cobalt_core::ids::IssueId;

    let context = require_context().await?;
    let app = state();
    let id = parse_id(&issue_id, IssueId::parse)?;
    app.db
        .disable_issue(&context, &id)
        .await
        .map_err(to_server_error)?;
    Ok(())
}

// --- 内側の道具 ------------------------------------------------------------

/// Tell whoever holds the ticket.
#[cfg(feature = "ssr")]
async fn notify(
    db: &cobalt_db::Db,
    issue: &cobalt_core::models::issue::Issue,
    actor: &cobalt_core::ids::UserId,
    is_new: bool,
) {
    use cobalt_core::models::notification::{NotificationCategory, NotificationSource};
    use cobalt_db::NewNotification;

    let summary = if is_new {
        format!("課題が発行されました：{}", issue.title)
    } else {
        format!("課題が更新されました：{}", issue.title)
    };
    let _ = db
        .notify(
            &issue.interested(),
            &NewNotification {
                category: if is_new {
                    NotificationCategory::IssueAssigned
                } else {
                    NotificationCategory::IssueChanged
                },
                source_kind: NotificationSource::Issue,
                source: issue.id.as_str(),
                actor: Some(actor),
                summary: &summary,
            },
        )
        .await;
}

/// Read a date, treating a blank as absent.
#[cfg(feature = "ssr")]
fn parse_day(raw: &str) -> Result<Option<chrono::NaiveDate>, ServerFnError> {
    match raw.trim() {
        "" => Ok(None),
        value => chrono::NaiveDate::parse_from_str(value, "%Y-%m-%d")
            .map(Some)
            .map_err(|_| ServerFnError::new("日付の形式が正しくありません")),
    }
}
