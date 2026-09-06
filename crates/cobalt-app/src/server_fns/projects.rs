//! プロジェクト管理（F-90, screens S-16）.
//!
//! The rate is the reason this module is careful. **A view is built per
//! caller**: the field is left out entirely for someone who may not see it,
//! rather than sent and hidden by the screen. A value that reaches the browser
//! has been disclosed, whatever the markup does with it afterwards
//! (`design/05_non_functional.md` §6.3).
//!
//! For the same reason the empty field and the undisclosed field look alike on
//! the wire. Telling them apart would say whether a figure exists.

use leptos::prelude::*;

use crate::server_fns::views::{ProjectDetailView, ProjectEdit, ProjectRowView};

/// The projects the caller takes part in (S-16-1).
#[server(ListProjects, "/api")]
pub async fn list_projects() -> Result<Vec<ProjectRowView>, ServerFnError> {
    use crate::server_fns::guard::{require_context, state};
    use crate::server_fns::support::to_server_error;
    use cobalt_core::authz::can_see_project_period;
    use cobalt_core::models::project::ProjectRole;

    let context = require_context().await?;
    let app = state();
    let projects = app
        .db
        .list_projects(&context)
        .await
        .map_err(to_server_error)?;

    Ok(projects
        .into_iter()
        .map(|project| ProjectRowView {
            is_manager: project.role_of(&context.user) == Some(ProjectRole::Manager),
            // 期間が見えない相手には終了の判定材料も渡さない。
            ended: can_see_project_period(&context, &project)
                && project
                    .ends_on
                    .is_some_and(|end| end < chrono::Utc::now().date_naive()),
            project_id: project.id.as_str().to_string(),
            name: project.name,
            member_count: project.members.len(),
        })
        .collect())
}

/// One project, shaped for whoever is asking (S-16-2).
#[server(GetProject, "/api")]
pub async fn get_project(project_id: String) -> Result<ProjectDetailView, ServerFnError> {
    use crate::server_fns::guard::{require_context, state};
    use crate::server_fns::support::{actor_label, parse_id, to_server_error};
    use cobalt_core::authz::{can_manage_project, can_see_project_period, can_see_project_rate};
    use cobalt_core::ids::ProjectId;
    use cobalt_core::models::project::ProjectRole;

    let context = require_context().await?;
    let app = state();
    let id = parse_id(&project_id, ProjectId::parse)?;
    let project = app
        .db
        .require_visible_project(&context, &id)
        .await
        .map_err(to_server_error)?;

    let mut members = Vec::new();
    for member in &project.members {
        members.push(crate::server_fns::views::ProjectMemberView {
            user_id: member.user.as_str().to_string(),
            name: actor_label(&app.db, &member.user).await?,
            is_manager: member.role == ProjectRole::Manager,
        });
    }

    let show_rate = can_see_project_rate(&context, &project);
    let show_period = can_see_project_period(&context, &project);
    let department = match &project.department {
        Some(department) => app
            .db
            .find_department(department)
            .await
            .map_err(to_server_error)?
            .map(|record| record.name)
            .unwrap_or_default(),
        None => String::new(),
    };

    Ok(ProjectDetailView {
        project_id: project.id.as_str().to_string(),
        name: project.name.clone(),
        department,
        is_manager: can_manage_project(&context, &project),
        // 見せない相手には項目ごと落とす。伏せた値を送らない。
        monthly_rate: show_rate.then_some(project.monthly_rate).flatten(),
        can_see_rate: show_rate,
        starts_on: show_period
            .then(|| project.starts_on.map(|d| d.to_string()))
            .flatten(),
        ends_on: show_period
            .then(|| project.ends_on.map(|d| d.to_string()))
            .flatten(),
        can_see_period: show_period,
        disclose_rate: project.disclose_rate,
        disclose_period: project.disclose_period,
        members,
    })
}

/// Create a project (E-16-01).
#[server(CreateProject, "/api")]
pub async fn create_project(name: String) -> Result<String, ServerFnError> {
    use crate::server_fns::guard::{require_context, state};
    use crate::server_fns::support::to_server_error;
    use cobalt_db::ProjectDraft;

    let context = require_context().await?;
    let app = state();
    // 所属は集合で順序が無い。作るたびに違う組織へ入らないよう並べて先頭を採る。
    let mut organizations: Vec<_> = context.organizations.iter().cloned().collect();
    organizations.sort_by(|left, right| left.as_str().cmp(right.as_str()));
    let Some(organization) = organizations.into_iter().next() else {
        return Err(ServerFnError::new(
            cobalt_core::messages::AFFILIATION_REQUIRED,
        ));
    };

    let draft = ProjectDraft {
        name,
        department: None,
        monthly_rate: None,
        starts_on: None,
        ends_on: None,
        disclose_rate: false,
        disclose_period: false,
    };
    let project = app
        .db
        .create_project(&context, organization, &draft)
        .await
        .map_err(to_server_error)?;
    Ok(project.id.as_str().to_string())
}

/// Change name, rate, period and disclosure (E-16-02, E-16-08).
#[server(SaveProject, "/api")]
pub async fn save_project(edit: ProjectEdit) -> Result<(), ServerFnError> {
    use crate::server_fns::guard::{require_context, state};
    use crate::server_fns::support::{parse_id, to_server_error};
    use cobalt_core::ids::{DepartmentId, ProjectId};
    use cobalt_db::ProjectDraft;

    let context = require_context().await?;
    let app = state();
    let id = parse_id(&edit.project_id, ProjectId::parse)?;

    let department = match edit.department_id.trim() {
        "" => None,
        raw => Some(parse_id(raw, DepartmentId::parse)?),
    };
    let monthly_rate = match edit.monthly_rate.trim() {
        "" => None,
        raw => Some(
            raw.parse::<u64>()
                .map_err(|_| ServerFnError::new("月額単価は0以上の数値で入力してください"))?,
        ),
    };

    let draft = ProjectDraft {
        name: edit.name,
        department,
        monthly_rate,
        starts_on: parse_day(&edit.starts_on)?,
        ends_on: parse_day(&edit.ends_on)?,
        disclose_rate: edit.disclose_rate,
        disclose_period: edit.disclose_period,
    };
    app.db
        .update_project(&context, &id, &draft)
        .await
        .map_err(to_server_error)?;
    Ok(())
}

/// Replace the members (E-16-03〜E-16-06).
///
/// The whole set travels at once. Adding and removing one at a time would let
/// an intermediate state be manager-less, and the rule is about the set.
#[server(SaveProjectMembers, "/api")]
pub async fn save_project_members(
    project_id: String,
    managers: String,
    members: String,
) -> Result<(), ServerFnError> {
    use crate::server_fns::guard::{require_context, state};
    use crate::server_fns::support::{parse_id, to_server_error};
    use cobalt_core::ids::{ProjectId, UserId};
    use cobalt_core::models::project::{ProjectMember, ProjectRole};

    let context = require_context().await?;
    let app = state();
    let id = parse_id(&project_id, ProjectId::parse)?;

    let mut wanted = Vec::new();
    for (list, role) in [
        (managers, ProjectRole::Manager),
        (members, ProjectRole::Member),
    ] {
        for raw in list.split(',').map(str::trim).filter(|s| !s.is_empty()) {
            wanted.push(ProjectMember {
                user: parse_id(raw, UserId::parse)?,
                role,
            });
        }
    }

    app.db
        .set_project_members(&context, &id, wanted)
        .await
        .map_err(to_server_error)?;
    Ok(())
}

/// Disable a project (E-16-07).
#[server(DeleteProject, "/api")]
pub async fn delete_project(project_id: String) -> Result<(), ServerFnError> {
    use crate::server_fns::guard::{require_context, state};
    use crate::server_fns::support::{parse_id, to_server_error};
    use cobalt_core::ids::ProjectId;

    let context = require_context().await?;
    let app = state();
    let id = parse_id(&project_id, ProjectId::parse)?;
    app.db
        .disable_project(&context, &id)
        .await
        .map_err(to_server_error)?;
    Ok(())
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
