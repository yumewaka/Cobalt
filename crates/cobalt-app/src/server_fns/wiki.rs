//! Wiki（F-12, screen S-11）.
//!
//! The body travels as Markdown in both directions. It is rendered by
//! `cobalt-core::markdown`, which drops raw HTML and allows only `http`,
//! `https`, `mailto` and relative links — and that rendering happens in the
//! browser, at the moment of display. Sending HTML from here would move the
//! safety decision onto the wire, where a caller that skipped the screen could
//! choose its own.
//!
//! Who may see a page is decided by `wiki_access` in the database layer, so
//! nothing in this module filters a list after the fact. A page one cannot see
//! is refused exactly as a missing one is.

use leptos::prelude::*;

use crate::server_fns::views::{WikiDetail, WikiPublication, WikiRow};

/// The pages this viewer may read (S-11-1).
///
/// `filter` is one of `all` / `mine` / `editable` / `private` (C-11-02).
#[server(GetWikiPages, "/api")]
pub async fn get_wiki_pages(filter: String) -> Result<Vec<WikiRow>, ServerFnError> {
    use crate::server_fns::guard::{require_context, state};
    use crate::server_fns::support::to_server_error;
    use cobalt_core::authz::wiki_access;

    let context = require_context().await?;
    let db = &state().db;
    let pages = db
        .list_wiki_pages(&context, parse_filter(&filter))
        .await
        .map_err(to_server_error)?;

    let mut rows = Vec::with_capacity(pages.len());
    for page in pages {
        rows.push(WikiRow {
            page_id: page.id.as_str().to_string(),
            title: page.title.clone(),
            status: status_word(page.status).to_string(),
            author_name: display_name_of(db, &page.author).await,
            updated_at: page.meta.updated_at.to_rfc3339(),
            editable: wiki_access(&context, &page).can_edit(),
        });
    }
    Ok(rows)
}

/// One page in full (S-11-2).
#[server(GetWikiPage, "/api")]
pub async fn get_wiki_page(page_id: String) -> Result<WikiDetail, ServerFnError> {
    use crate::server_fns::guard::{require_context, state};
    use crate::server_fns::support::{parse_id, to_server_error};
    use cobalt_core::authz::{can_administer_wiki, wiki_access};
    use cobalt_core::ids::WikiPageId;

    let context = require_context().await?;
    let db = &state().db;
    let id = parse_id(&page_id, WikiPageId::parse)?;
    let page = db
        .require_visible_wiki(&context, &id)
        .await
        .map_err(to_server_error)?;

    let updated_by = match &page.meta.updated_by {
        cobalt_core::models::common::ActorRef::User(user) => display_name_of(db, user).await,
        cobalt_core::models::common::ActorRef::System => "システム".to_string(),
    };

    Ok(WikiDetail {
        page_id: page.id.as_str().to_string(),
        title: page.title.clone(),
        body: page.body.clone(),
        status: status_word(page.status).to_string(),
        scope_label: scope_label(db, &page).await,
        author_name: display_name_of(db, &page.author).await,
        updated_by,
        updated_at: page.meta.updated_at.to_rfc3339(),
        body_updated_at: page
            .body_updated_at
            .map(|at| at.to_rfc3339())
            .unwrap_or_default(),
        editable: wiki_access(&context, &page).can_edit(),
        administrable: can_administer_wiki(&context, &page),
    })
}

/// Create a page and return its identifier (E-11-01).
///
/// Always private to begin with, whatever the caller says: publishing is a
/// separate, deliberate act (§7).
#[server(CreateWikiPage, "/api")]
pub async fn create_wiki_page(title: String) -> Result<String, ServerFnError> {
    use crate::server_fns::guard::{require_context, state};
    use crate::server_fns::support::to_server_error;

    let context = require_context().await?;
    let page = state()
        .db
        .create_wiki_page(&context, &title)
        .await
        .map_err(to_server_error)?;
    Ok(page.id.as_str().to_string())
}

/// Save the title and body (E-11-06).
///
/// `seen_at` is the `body_updated_at` the editor started from; when somebody
/// else has saved since, this refuses with 「この Wiki は他のユーザーによって
/// 更新されました」 unless `overwrite` says the person chose to go ahead.
#[server(SaveWikiBody, "/api")]
pub async fn save_wiki_body(
    page_id: String,
    title: String,
    body: String,
    seen_at: String,
    overwrite: bool,
) -> Result<String, ServerFnError> {
    use crate::server_fns::guard::{require_context, state};
    use crate::server_fns::support::{parse_id, to_server_error};
    use cobalt_core::ids::WikiPageId;

    let context = require_context().await?;
    let id = parse_id(&page_id, WikiPageId::parse)?;
    let seen = parse_stamp(&seen_at);

    let page = state()
        .db
        .update_wiki_body(&context, &id, &title, &body, seen, overwrite)
        .await
        .map_err(to_server_error)?;
    // 次の保存が比べる版を返す。画面はこれを持ち直す。
    Ok(page
        .body_updated_at
        .map(|at| at.to_rfc3339())
        .unwrap_or_default())
}

/// What S-11-4 shows.
#[server(GetWikiPublication, "/api")]
pub async fn get_wiki_publication(page_id: String) -> Result<WikiPublication, ServerFnError> {
    use crate::server_fns::guard::{forbidden, require_context, state};
    use crate::server_fns::support::{parse_id, to_server_error};
    use cobalt_core::authz::can_administer_wiki;
    use cobalt_core::ids::WikiPageId;
    use cobalt_core::models::common::PrincipalRef;

    let context = require_context().await?;
    let db = &state().db;
    let id = parse_id(&page_id, WikiPageId::parse)?;
    let page = db
        .require_visible_wiki(&context, &id)
        .await
        .map_err(to_server_error)?;
    // 公開設定は作成者だけのもの（§6）。読むこと自体を断る。
    if !can_administer_wiki(&context, &page) {
        return Err(forbidden());
    }

    let mut departments = Vec::new();
    for entry in &page.publish_departments {
        if let PrincipalRef::Department(department) = &entry.principal {
            departments.push(crate::server_fns::views::PrincipalSummary {
                id: department.as_str().to_string(),
                name: db
                    .find_department(department)
                    .await
                    .ok()
                    .flatten()
                    .map(|found| found.name)
                    .unwrap_or_else(|| department.as_str().to_string()),
            });
        }
    }
    let mut editors = Vec::new();
    for entry in &page.editors {
        if let PrincipalRef::User(user) = &entry.principal {
            editors.push(crate::server_fns::views::PrincipalSummary {
                id: user.as_str().to_string(),
                name: display_name_of(db, user).await,
            });
        }
    }

    Ok(WikiPublication {
        page_id: page.id.as_str().to_string(),
        title: page.title.clone(),
        status: status_word(page.status).to_string(),
        scope: match page.publish_scope {
            Some(cobalt_core::models::wiki::PublishScope::Organization) => "organization",
            Some(cobalt_core::models::wiki::PublishScope::Departments) => "departments",
            None => "",
        }
        .to_string(),
        departments,
        include_descendants: page.include_descendant_departments,
        editors,
    })
}

/// Save the publication settings (S-11-4).
///
/// `departments` and `editors` arrive comma-separated — a form encoding has no
/// way to send an empty list, and both may legitimately be empty.
#[server(SaveWikiPublication, "/api")]
pub async fn save_wiki_publication(
    page_id: String,
    status: String,
    scope: String,
    departments: String,
    include_descendants: bool,
    editors: String,
) -> Result<(), ServerFnError> {
    use crate::server_fns::guard::{require_context, state};
    use crate::server_fns::support::{parse_id, split_list, to_server_error};
    use cobalt_core::ids::{DepartmentId, UserId, WikiPageId};
    use cobalt_core::models::wiki::{PublishScope, WikiStatus};
    use cobalt_db::PublishSettings;

    let context = require_context().await?;
    let id = parse_id(&page_id, WikiPageId::parse)?;

    let mut wanted_departments = Vec::new();
    for raw in split_list(&departments) {
        wanted_departments.push(parse_id(&raw, DepartmentId::parse)?);
    }
    let mut wanted_editors = Vec::new();
    for raw in split_list(&editors) {
        wanted_editors.push(parse_id(&raw, UserId::parse)?);
    }

    let settings = PublishSettings {
        status: if status == "published" {
            WikiStatus::Published
        } else {
            WikiStatus::Private
        },
        scope: match scope.as_str() {
            "organization" => Some(PublishScope::Organization),
            "departments" => Some(PublishScope::Departments),
            _ => None,
        },
        departments: wanted_departments,
        include_descendants,
        editors: wanted_editors,
    };

    state()
        .db
        .update_wiki_publication(&context, &id, &settings)
        .await
        .map(|_| ())
        .map_err(to_server_error)
}

/// Disable a page (E-11-19).
#[server(DeleteWikiPage, "/api")]
pub async fn delete_wiki_page(page_id: String) -> Result<(), ServerFnError> {
    use crate::server_fns::guard::{require_context, state};
    use crate::server_fns::support::{parse_id, to_server_error};
    use cobalt_core::ids::WikiPageId;

    let context = require_context().await?;
    let id = parse_id(&page_id, WikiPageId::parse)?;
    state()
        .db
        .delete_wiki_page(&context, &id)
        .await
        .map_err(to_server_error)
}

// --- 内側の道具 ------------------------------------------------------------

/// Read the filter word of C-11-02.
#[cfg(feature = "ssr")]
fn parse_filter(raw: &str) -> cobalt_db::WikiFilter {
    match raw {
        "mine" => cobalt_db::WikiFilter::Mine,
        "editable" => cobalt_db::WikiFilter::Editable,
        "private" => cobalt_db::WikiFilter::Private,
        _ => cobalt_db::WikiFilter::All,
    }
}

/// The wire word of a status.
#[cfg(feature = "ssr")]
fn status_word(status: cobalt_core::models::wiki::WikiStatus) -> &'static str {
    match status {
        cobalt_core::models::wiki::WikiStatus::Private => "private",
        cobalt_core::models::wiki::WikiStatus::Published => "published",
    }
}

/// 「公開（営業部・開発部）」 as the badge shows it (C-11-05).
#[cfg(feature = "ssr")]
async fn scope_label(db: &cobalt_db::Db, page: &cobalt_core::models::wiki::WikiPage) -> String {
    use cobalt_core::models::common::PrincipalRef;
    use cobalt_core::models::wiki::{PublishScope, WikiStatus};

    if page.status != WikiStatus::Published {
        return "非公開".to_string();
    }
    match page.publish_scope {
        Some(PublishScope::Organization) => "公開（自組織全体）".to_string(),
        Some(PublishScope::Departments) => {
            let mut names = Vec::new();
            for entry in &page.publish_departments {
                if let PrincipalRef::Department(department) = &entry.principal {
                    let name = db
                        .find_department(department)
                        .await
                        .ok()
                        .flatten()
                        .map(|found| found.name)
                        .unwrap_or_else(|| department.as_str().to_string());
                    names.push(name);
                }
            }
            if names.is_empty() {
                // 公開なのに範囲が空。保存では起きないが、古い記録への保険。
                "公開".to_string()
            } else {
                format!("公開（{}）", names.join("・"))
            }
        }
        None => "公開".to_string(),
    }
}

/// Somebody's display name, with 「（削除済み）」 when they are gone
/// (`screen_notification.md` §7 と同じ扱い).
#[cfg(feature = "ssr")]
async fn display_name_of(db: &cobalt_db::Db, user: &cobalt_core::ids::UserId) -> String {
    match db.find_user(user).await {
        Ok(Some(found)) if found.meta.is_active() => found.display_name(),
        Ok(Some(found)) => format!(
            "{}{}",
            found.display_name(),
            cobalt_core::messages::DELETED_SUFFIX
        ),
        _ => user.as_str().to_string(),
    }
}

/// Read the stamp the editor started from.
#[cfg(feature = "ssr")]
fn parse_stamp(raw: &str) -> Option<chrono::DateTime<chrono::Utc>> {
    chrono::DateTime::parse_from_rfc3339(raw.trim())
        .ok()
        .map(|at| at.with_timezone(&chrono::Utc))
}
