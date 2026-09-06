//! Shared server-side helpers for the management screens (SSR only).

use cobalt_core::authz::AuthContext;
use cobalt_core::ids::{DepartmentId, UserId};
use cobalt_core::models::common::PrincipalRef;
use cobalt_core::models::org::{AdminGrant, Department};
use cobalt_db::Db;
use leptos::prelude::ServerFnError;

use crate::server_fns::views::{GrantRow, GrantSource};

/// The full path of a department, e.g. 「営業部 / 第一営業課」
/// (`design/10_standard_ui.md` §3.5).
///
/// The search builds the same strings, so there is one implementation and
/// both sides read alike.
pub fn department_path(all: &[Department], id: &DepartmentId) -> String {
    cobalt_db::department_path(all, id)
}

/// Turn grants into rows, resolving each target's path.
pub fn grant_rows(all: &[Department], grants: &[AdminGrant], source: GrantSource) -> Vec<GrantRow> {
    grants
        .iter()
        .map(|grant| GrantRow {
            id: grant.id.as_str().to_string(),
            target_department_id: grant.target_department.as_str().to_string(),
            target_department_path: department_path(all, &grant.target_department),
            include_descendants: grant.include_descendants,
            source: source.clone(),
        })
        .collect()
}

/// The grants a person holds through the departments they belong to, each
/// labelled with the department it came from (`design/screen_user.md` C-04-08).
///
/// # Errors
/// Propagates a database failure.
pub async fn inherited_grant_rows(
    db: &Db,
    all: &[Department],
    user: &UserId,
) -> Result<Vec<GrantRow>, ServerFnError> {
    let affiliations = db
        .list_affiliations_of_user(user)
        .await
        .map_err(to_server_error)?;
    let mut rows = Vec::new();
    for affiliation in affiliations {
        let Some(department) = affiliation.department else {
            continue;
        };
        let Some(record) = all.iter().find(|candidate| candidate.id == department) else {
            continue;
        };
        let grants = db
            .list_grants_of_department(&department)
            .await
            .map_err(to_server_error)?;
        rows.extend(grant_rows(
            all,
            &grants,
            GrantSource::Inherited {
                department_id: record.id.as_str().to_string(),
                department_name: record.name.clone(),
            },
        ));
    }
    Ok(rows)
}

/// The grants held by a department itself.
pub fn direct_department_grants(all: &[Department], grants: &[AdminGrant]) -> Vec<GrantRow> {
    grant_rows(all, grants, GrantSource::Direct)
}

/// Whether the caller may administer the user described by `affiliations`
/// (`design/08_authz.md` §3.2).
pub fn may_manage_user(
    context: &AuthContext,
    affiliations: &[cobalt_core::models::org::Affiliation],
) -> bool {
    cobalt_core::authz::can_manage_user(
        context,
        affiliations
            .iter()
            .map(|affiliation| (&affiliation.organization, affiliation.department.as_ref())),
    )
}

/// The label to record in the audit log for the acting user
/// (`design/09_runtime_spec.md` §10).
///
/// # Errors
/// Propagates a database failure.
pub async fn actor_label(db: &Db, actor: &UserId) -> Result<String, ServerFnError> {
    Ok(db
        .find_user(actor)
        .await
        .map_err(to_server_error)?
        .map(|user| user.display_name())
        .unwrap_or_else(|| actor.to_string()))
}

/// Split a comma-separated argument, dropping the empty pieces.
///
/// Lists travel as text because the form encoding that carries
/// server-function arguments has no way to spell an empty sequence, and
/// several of ours are legitimately empty.
pub fn split_list(raw: &str) -> Vec<String> {
    raw.split(',')
        .map(str::trim)
        .filter(|piece| !piece.is_empty())
        .map(str::to_string)
        .collect()
}

/// A timestamp as the listings show it (`design/10_standard_ui.md` §3.4).
///
/// The server renders in UTC; the browser's zone is applied on hydration where
/// it matters. Same day gives `HH:MM`, same year `MM-DD HH:MM`, older the full
/// date.
pub fn format_timestamp(at: chrono::DateTime<chrono::Utc>) -> String {
    use chrono::Datelike;

    let now = chrono::Utc::now();
    if at.date_naive() == now.date_naive() {
        at.format("%H:%M").to_string()
    } else if at.year() == now.year() {
        at.format("%m-%d %H:%M").to_string()
    } else {
        at.format("%Y-%m-%d %H:%M").to_string()
    }
}

/// Turn a database failure into the wording a screen can show.
pub fn to_server_error(error: cobalt_db::DbError) -> ServerFnError {
    // 画面に出るのは「読み込みに失敗しました」だけで、何が起きたのかは
    // どこにも残らない。500 を返すたびに理由を記録する——**中身は残さない**
    // （`design/05_non_functional.md` §8）。`DbError` が運ぶのは自分たちの
    // 文言と、データベースが返した構造上の誤りである。
    tracing::warn!(%error, "サーバ側の処理に失敗しました");
    ServerFnError::new(error.to_string())
}

/// Turn a domain refusal into the wording a screen can show.
pub fn to_domain_error(error: cobalt_core::CoreError) -> ServerFnError {
    ServerFnError::new(error.to_string())
}

/// Parse an identifier that arrived from the browser.
///
/// # Errors
/// [`ServerFnError`] carrying 「IDの形式が正しくありません」.
pub fn parse_id<T, F>(raw: &str, parse: F) -> Result<T, ServerFnError>
where
    F: Fn(&str) -> Result<T, cobalt_core::CoreError>,
{
    parse(raw).map_err(to_domain_error)
}

/// The principal a grant belongs to, as stored.
pub fn user_holder(user: &UserId) -> PrincipalRef {
    PrincipalRef::User(user.clone())
}
