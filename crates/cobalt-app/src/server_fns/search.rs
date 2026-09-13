//! Member search (F-06, screen S-05).
//!
//! The rule that shapes this whole file is the tenant boundary
//! (`design/08_authz.md` §10): an ordinary search never leaves the searcher's
//! own organizations. Another organization is reachable only by naming its
//! identifier outright, and what comes back from there is names, departments
//! and identifiers — never a mail address or 付加情報.

use leptos::prelude::*;

use crate::server_fns::views::{SearchResults, UserProfile};

/// Search for organizations, departments and people.
///
/// - `kinds` limits what may come back, so the results never offer something
///   the calling screen could not accept. Comma-separated, e.g.
///   `"user,department"`.
/// - `organization_ids` empty searches the caller's own organizations; when it
///   names organizations, the search is confined to those (each still checked
///   against the caller's reach). Comma-separated.
/// - `cross_organization_id` additionally searches one organization by
///   identifier, returning the reduced projection of `design/08_authz.md` §10.
///
/// The two lists travel as text rather than as sequences: the form encoding
/// that carries server-function arguments has no way to spell an empty
/// sequence, and both of these are legitimately empty — the global search
/// names no organization, and unticking every filter names no kind.
#[server(SearchMembers, "/api")]
pub async fn search_members(
    query: String,
    kinds: String,
    organization_ids: String,
    cross_organization_id: String,
    /// 組織のメンバーを足し引きする画面（S-03）が、その組織を名乗る。
    /// 名乗った相手を管理できる人にだけ、全組織の検索を許す。
    adding_to_organization_id: String,
) -> Result<SearchResults, ServerFnError> {
    use crate::server_fns::guard::{require_context, state};
    use crate::server_fns::support::{parse_id, split_list, to_domain_error, to_server_error};
    use crate::server_fns::views::{PrincipalKind, SearchGroup, SearchHit};
    use cobalt_core::ids::OrganizationId;
    use cobalt_core::messages;
    use cobalt_db::SearchRequest;

    let context = require_context().await?;
    let db = &state().db;

    let Some(needle) = cobalt_core::search::normalize_query(&query).map_err(to_domain_error)?
    else {
        return Ok(SearchResults::default());
    };

    let kinds: Vec<PrincipalKind> = split_list(&kinds)
        .iter()
        .filter_map(|raw| PrincipalKind::parse(raw))
        .collect();
    if kinds.is_empty() {
        return Ok(SearchResults::default());
    }

    let mut organizations = Vec::new();
    for raw in split_list(&organization_ids) {
        organizations.push(parse_id(&raw, OrganizationId::parse)?);
    }
    // 組織のメンバー管理からの求めか。**権限はここで確かめる**——画面が
    // 名乗っただけで検索範囲が広がってはいけない（要望 2026-09-13）。
    let adding_to = match adding_to_organization_id.trim() {
        "" => None,
        raw => Some(parse_id(raw, OrganizationId::parse)?),
    };
    let mut department_organizations = Vec::new();
    let mut all_organizations = false;
    if let Some(organization) = &adding_to {
        // 部署はその組織のものだけ。他の組織の部署は足せない。
        department_organizations.push(organization.clone());
        // ユーザは全組織から。管理者がメンバーを足すのに、相手が既に
        // 見える範囲にいる必要はない。
        all_organizations = cobalt_core::authz::can_register_user(&context, organization);
    }

    // A malformed identifier is reported as a format problem; a well-formed
    // one that names nothing is reported as absent, and in neither case is
    // anything about the other organization disclosed.
    let named = cross_organization_id.trim();
    let mut cross_organization_error = None;
    let cross_organization = match named {
        "" => None,
        raw => match OrganizationId::parse(raw) {
            Ok(id) => Some(id),
            Err(_) => {
                cross_organization_error = Some("組織IDの形式が正しくありません".to_string());
                None
            }
        },
    };

    let outcome = db
        .search_principals(
            &context,
            &SearchRequest {
                needle,
                kinds,
                organizations,
                cross_organization,
                department_organizations,
                all_organizations,
            },
        )
        .await
        .map_err(to_server_error)?;

    if outcome.cross_organization_missing {
        cross_organization_error = Some(messages::CROSS_ORG_NOT_FOUND.to_string());
    } else if outcome.cross_organization_empty {
        cross_organization_error =
            Some("指定された組織に該当するユーザ・部署が見つかりません".to_string());
    }

    Ok(SearchResults {
        groups: outcome
            .groups
            .into_iter()
            .map(|group| SearchGroup {
                organization_id: group.organization.as_str().to_string(),
                organization_name: group.organization_name,
                is_own: group.is_own,
                hits: group
                    .hits
                    .into_iter()
                    .map(|hit| SearchHit {
                        kind: hit.kind,
                        id: hit.id,
                        name: hit.name,
                        detail: hit.detail,
                    })
                    .collect(),
            })
            .collect(),
        cross_organization_error,
    })
}

/// The profile card for one person (`design/10_standard_ui.md` §1.4).
///
/// The mail address and 付加情報 are included only for someone the caller
/// shares an organization with; a person reached across the boundary shows
/// name, department and identifier alone (`design/08_authz.md` §10).
#[server(GetUserProfile, "/api")]
pub async fn get_user_profile(user_id: String) -> Result<UserProfile, ServerFnError> {
    use crate::server_fns::guard::{forbidden, require_context, state};
    use crate::server_fns::support::{department_path, may_manage_user, parse_id, to_server_error};
    use cobalt_core::ids::UserId;

    let context = require_context().await?;
    let db = &state().db;
    let id = parse_id(&user_id, UserId::parse)?;

    let user = db
        .find_user(&id)
        .await
        .map_err(to_server_error)?
        .ok_or_else(forbidden)?;
    if !user.meta.is_active() {
        return Err(forbidden());
    }
    let affiliations = db
        .list_affiliations_of_user(&id)
        .await
        .map_err(to_server_error)?;
    let departments = db.list_all_departments().await.map_err(to_server_error)?;

    let shares_organization = affiliations
        .iter()
        .any(|affiliation| context.belongs_to_organization(&affiliation.organization));

    let mut lines = Vec::new();
    for affiliation in &affiliations {
        let Some(organization) = db
            .find_organization(&affiliation.organization)
            .await
            .map_err(to_server_error)?
        else {
            continue;
        };
        let line = match &affiliation.department {
            Some(department) => format!(
                "{} / {}",
                organization.name,
                department_path(&departments, department)
            ),
            None => organization.name,
        };
        lines.push(line);
    }

    Ok(UserProfile {
        id: user.id.as_str().to_string(),
        display_name: user.display_name(),
        title: user.title.clone(),
        affiliations: lines,
        email: shares_organization.then(|| user.email.clone()),
        extra_info: shares_organization
            .then_some(user.extra_info.clone())
            .flatten(),
        can_manage: may_manage_user(&context, &affiliations),
    })
}
