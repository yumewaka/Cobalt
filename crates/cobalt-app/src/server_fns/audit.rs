//! 監査ログ（F-15, screen S-15）.
//!
//! Reading only. `screen_audit.md` E-15-07 says the log offers no edit and no
//! delete, so there is nothing here that writes one — the records are appended
//! by whatever operation caused them, and removed only by the retention job.
//!
//! Reaching this at all needs the 「管理者」 organization (§7). The screen is
//! hidden from everybody else, but the check that matters is the one here.

use leptos::prelude::*;

use crate::server_fns::views::AuditFeed;

/// How many rows one page carries (C-15-06 shows 「1〜50件」).
pub const AUDIT_PAGE: usize = 50;

/// One page of the audit log, filtered as S-15 asks.
///
/// Dates arrive as `YYYY-MM-DD`; `to` covers the whole of that day, because
/// somebody who types 「〜8月8日」 means the end of the 8th, not its start.
#[server(SearchAuditLogs, "/api")]
#[allow(clippy::too_many_arguments)]
pub async fn search_audit_logs(
    from: String,
    to: String,
    actor: String,
    category: String,
    result: String,
    target: String,
    page: u32,
) -> Result<AuditFeed, ServerFnError> {
    use crate::server_fns::guard::{forbidden, require_context, state};
    use crate::server_fns::support::to_server_error;
    use cobalt_core::authz::can_administer_system;
    use cobalt_db::AuditQuery;

    let context = require_context().await?;
    if !can_administer_system(&context) {
        return Err(forbidden());
    }

    let query = AuditQuery {
        from: parse_stamp(&from),
        // 終わりの日は「その日いっぱい」を意味する。
        to: parse_stamp(&to).map(|at| at + chrono::Duration::days(1)),
        actor: some_text(&actor),
        category: parse_category(&category),
        result: parse_result(&result),
        target: some_text(&target),
        limit: AUDIT_PAGE,
        offset: page as usize * AUDIT_PAGE,
    };

    let found = state()
        .db
        .search_audit_logs(&query)
        .await
        .map_err(to_server_error)?;

    Ok(AuditFeed {
        rows: found.entries.iter().map(to_row).collect(),
        total: found.total,
        too_many_to_export: found.total > EXPORT_MAX,
    })
}

/// Most rows one export may carry (`design/05_non_functional.md` §6.5).
///
/// Kept here as well as on the export route so the screen can grey the button
/// out before anybody presses it.
pub const EXPORT_MAX: usize = 100_000;

// --- 内側の道具 ------------------------------------------------------------

/// Shape one record for the table.
#[cfg(feature = "ssr")]
fn to_row(entry: &cobalt_core::models::system::AuditLog) -> crate::server_fns::views::AuditRow {
    use crate::server_fns::views::AuditRow;
    use cobalt_core::models::system::AuditResult;

    AuditRow {
        entry_id: entry.id.as_str().to_string(),
        occurred_at: entry.occurred_at.to_rfc3339(),
        actor_label: entry.actor_label.clone(),
        actor_id: entry
            .actor
            .as_ref()
            .map(|user| user.as_str().to_string())
            .unwrap_or_default(),
        category: category_label(entry.category).to_string(),
        category_word: category_word(entry.category).to_string(),
        action: entry.action.clone(),
        target_kind: entry.target_kind.clone().unwrap_or_default(),
        target_id: entry.target.clone().unwrap_or_default(),
        target_label: entry.target_label.clone().unwrap_or_default(),
        result: match entry.result {
            AuditResult::Success => "成功",
            AuditResult::Failure => "失敗",
        }
        .to_string(),
        remote_addr: entry.remote_addr.clone().unwrap_or_default(),
        detail: entry.detail.clone().unwrap_or_default(),
    }
}

/// The Japanese name of a category, as the table shows it.
#[cfg(feature = "ssr")]
fn category_label(category: cobalt_core::models::system::AuditCategory) -> &'static str {
    use cobalt_core::models::system::AuditCategory as C;
    match category {
        C::Login => "ログイン",
        C::Organization => "組織",
        C::Department => "部署",
        C::User => "ユーザ",
        C::Permission => "権限変更",
        C::File => "ファイル操作",
        C::SystemSetting => "システム設定",
        C::Backup => "バックアップ",
    }
}

/// The wire word of a category.
#[cfg(feature = "ssr")]
fn category_word(category: cobalt_core::models::system::AuditCategory) -> &'static str {
    use cobalt_core::models::system::AuditCategory as C;
    match category {
        C::Login => "login",
        C::Organization => "organization",
        C::Department => "department",
        C::User => "user",
        C::Permission => "permission",
        C::File => "file",
        C::SystemSetting => "system_setting",
        C::Backup => "backup",
    }
}

/// Read a category word, `None` for 「すべて」.
#[cfg(feature = "ssr")]
fn parse_category(raw: &str) -> Option<cobalt_core::models::system::AuditCategory> {
    use cobalt_core::models::system::AuditCategory as C;
    Some(match raw {
        "login" => C::Login,
        "organization" => C::Organization,
        "department" => C::Department,
        "user" => C::User,
        "permission" => C::Permission,
        "file" => C::File,
        "system_setting" => C::SystemSetting,
        "backup" => C::Backup,
        _ => return None,
    })
}

/// Read a result word, `None` for 「すべて」.
#[cfg(feature = "ssr")]
fn parse_result(raw: &str) -> Option<cobalt_core::models::system::AuditResult> {
    use cobalt_core::models::system::AuditResult;
    match raw {
        "success" => Some(AuditResult::Success),
        "failure" => Some(AuditResult::Failure),
        _ => None,
    }
}

/// A `YYYY-MM-DD` from the screen, as the start of that day in UTC.
#[cfg(feature = "ssr")]
fn parse_stamp(raw: &str) -> Option<chrono::DateTime<chrono::Utc>> {
    let raw = raw.trim();
    if raw.is_empty() {
        return None;
    }
    chrono::NaiveDate::parse_from_str(raw, "%Y-%m-%d")
        .ok()
        .and_then(|date| date.and_hms_opt(0, 0, 0))
        .map(|at| at.and_utc())
}

/// `None` for an empty box.
#[cfg(feature = "ssr")]
fn some_text(raw: &str) -> Option<String> {
    (!raw.trim().is_empty()).then(|| raw.trim().to_string())
}
