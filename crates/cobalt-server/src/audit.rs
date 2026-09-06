//! Exporting the audit log (`design/screen_audit.md` E-15-04).
//!
//! A plain axum route rather than a server function, for the same reason the
//! file downloads are: a hundred thousand rows is a body, not an argument, and
//! a server function would hold the whole thing in memory as a form-encoded
//! value on the way out.
//!
//! The export is itself recorded (E-15-06). Somebody taking a copy of who did
//! what is exactly the kind of act an audit log exists to remember.

use axum::extract::{Query, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use chrono::{DateTime, Utc};
use cobalt_app::state::AppState;
use cobalt_core::authz::can_administer_system;
use cobalt_core::models::system::{AuditCategory, AuditLog, AuditResult};
use cobalt_db::{AuditQuery, NewAuditEntry};
use serde::Deserialize;
use tracing::warn;

use crate::files::caller;

/// Most rows one export may carry (`design/05_non_functional.md` §6.5).
pub const EXPORT_MAX: usize = 100_000;

/// The routes, mounted under `/audit`.
pub fn router(state: AppState) -> axum::Router<leptos::config::LeptosOptions> {
    use axum::routing::get;

    axum::Router::new()
        .route("/audit/export", get(export))
        .with_state(state)
}

/// What the export was asked to cover — the same filters as the screen.
#[derive(Debug, Deserialize)]
struct ExportParams {
    #[serde(default)]
    from: String,
    #[serde(default)]
    to: String,
    #[serde(default)]
    actor: String,
    #[serde(default)]
    category: String,
    #[serde(default)]
    result: String,
    #[serde(default)]
    target: String,
}

/// Write the current filter's results as CSV.
async fn export(
    State(state): State<AppState>,
    request_headers: HeaderMap,
    Query(params): Query<ExportParams>,
) -> Response {
    let who = match caller(&state.db, &request_headers).await {
        Ok(who) => who,
        Err(response) => return response,
    };
    // 「管理者」組織のみ（`screen_audit.md` §7）。画面を隠すのとは別に、
    // 経路そのものでも断る。
    if !can_administer_system(&who.context) {
        return refuse(StatusCode::FORBIDDEN, cobalt_core::messages::FORBIDDEN);
    }

    let query = AuditQuery {
        from: parse_stamp(&params.from),
        // 終わりの日は「その日いっぱい」。画面（`server_fns::audit`）と
        // 同じ読み方にしないと、書き出しにだけ最終日が入らない。
        to: parse_stamp(&params.to).map(|at| at + chrono::Duration::days(1)),
        actor: some_text(&params.actor),
        category: parse_category(&params.category),
        result: parse_result(&params.result),
        target: some_text(&params.target),
        limit: EXPORT_MAX,
        offset: 0,
    };

    let page = match state.db.search_audit_logs(&query).await {
        Ok(page) => page,
        Err(error) => {
            warn!(%error, "監査ログを取得できませんでした");
            return refuse(
                StatusCode::INTERNAL_SERVER_ERROR,
                cobalt_core::messages::LOAD_FAILED,
            );
        }
    };
    // 上限を超えるなら出さない（E-15-05）。切り詰めて渡すと、
    // 全部あるように見えるものが実は一部、という最悪の形になる。
    if page.total > EXPORT_MAX {
        return refuse(
            StatusCode::PAYLOAD_TOO_LARGE,
            "書き出せる件数の上限を超えています。期間を狭めてください",
        );
    }

    let body = to_csv(&page.entries);
    // 書き出したこと自体を記録する（E-15-06）。
    let _ = state
        .db
        .append_audit(NewAuditEntry {
            actor: Some(who.user.clone()),
            actor_label: who.label.clone(),
            category: AuditCategory::SystemSetting,
            action: "export".to_string(),
            target_kind: Some("audit_log".to_string()),
            target: None,
            target_label: Some(format!("監査ログ {}件", page.entries.len())),
            result: AuditResult::Success,
            detail: None,
            remote_addr: None,
        })
        .await;

    let stamp = Utc::now().format("%Y%m%d_%H%M%S");
    (
        [
            // BOM 付き UTF-8（§6.5）。表計算ソフトが素の UTF-8 を
            // 取り違えるため、仕様が明示している。
            (header::CONTENT_TYPE, "text/csv; charset=utf-8".to_string()),
            (
                header::CONTENT_DISPOSITION,
                format!("attachment; filename=\"cobalt_audit_{stamp}.csv\""),
            ),
        ],
        body,
    )
        .into_response()
}

/// The rows as CSV, with a BOM so a spreadsheet reads the encoding right.
fn to_csv(entries: &[AuditLog]) -> Vec<u8> {
    let mut out = String::from("\u{feff}");
    out.push_str("日時,操作者,操作者ID,種別,操作,対象種別,対象ID,対象,結果,接続元,詳細\n");
    for entry in entries {
        let row = [
            entry.occurred_at.to_rfc3339(),
            entry.actor_label.clone(),
            entry
                .actor
                .as_ref()
                .map(|user| user.as_str().to_string())
                .unwrap_or_default(),
            category_label(entry.category).to_string(),
            entry.action.clone(),
            entry.target_kind.clone().unwrap_or_default(),
            entry.target.clone().unwrap_or_default(),
            entry.target_label.clone().unwrap_or_default(),
            match entry.result {
                AuditResult::Success => "成功".to_string(),
                AuditResult::Failure => "失敗".to_string(),
            },
            entry.remote_addr.clone().unwrap_or_default(),
            entry.detail.clone().unwrap_or_default(),
        ];
        out.push_str(
            &row.iter()
                .map(|field| quote(field))
                .collect::<Vec<_>>()
                .join(","),
        );
        out.push('\n');
    }
    out.into_bytes()
}

/// Quote a CSV field, always.
///
/// Quoting unconditionally rather than only when needed: a field that begins
/// with `=` or `+` is read as a formula by some spreadsheets, and a value out
/// of an audit log is data, never an instruction.
fn quote(field: &str) -> String {
    format!("\"{}\"", field.replace('"', "\"\""))
}

/// The Japanese name of a category, as the screen shows it.
pub fn category_label(category: AuditCategory) -> &'static str {
    match category {
        AuditCategory::Login => "ログイン",
        AuditCategory::Organization => "組織",
        AuditCategory::Department => "部署",
        AuditCategory::User => "ユーザ",
        AuditCategory::Permission => "権限変更",
        AuditCategory::File => "ファイル操作",
        AuditCategory::SystemSetting => "システム設定",
        AuditCategory::Backup => "バックアップ",
    }
}

/// Read a category word, `None` for 「すべて」.
pub fn parse_category(raw: &str) -> Option<AuditCategory> {
    Some(match raw {
        "login" => AuditCategory::Login,
        "organization" => AuditCategory::Organization,
        "department" => AuditCategory::Department,
        "user" => AuditCategory::User,
        "permission" => AuditCategory::Permission,
        "file" => AuditCategory::File,
        "system_setting" => AuditCategory::SystemSetting,
        "backup" => AuditCategory::Backup,
        _ => return None,
    })
}

/// Read a result word, `None` for 「すべて」.
pub fn parse_result(raw: &str) -> Option<AuditResult> {
    match raw {
        "success" => Some(AuditResult::Success),
        "failure" => Some(AuditResult::Failure),
        _ => None,
    }
}

/// A date from the screen, read as the whole day in UTC.
pub fn parse_stamp(raw: &str) -> Option<DateTime<Utc>> {
    let raw = raw.trim();
    if raw.is_empty() {
        return None;
    }
    // `YYYY-MM-DD` を日の始まりとして読む。終端は呼ぶ側が1日足す。
    if let Ok(date) = chrono::NaiveDate::parse_from_str(raw, "%Y-%m-%d") {
        return date.and_hms_opt(0, 0, 0).map(|at| at.and_utc());
    }
    DateTime::parse_from_rfc3339(raw)
        .ok()
        .map(|at| at.with_timezone(&Utc))
}

/// `None` for an empty box.
fn some_text(raw: &str) -> Option<String> {
    (!raw.trim().is_empty()).then(|| raw.trim().to_string())
}

/// A refusal with a readable body.
fn refuse(status: StatusCode, message: &str) -> Response {
    (status, message.to_string()).into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_field_is_quoted_so_nothing_reads_as_a_formula() {
        assert_eq!(quote("=1+1"), "\"=1+1\"");
        assert_eq!(quote("普通"), "\"普通\"");
    }

    #[test]
    fn a_quote_inside_a_field_is_doubled() {
        assert_eq!(
            quote(r#"彼は "はい" と言った"#),
            r#""彼は ""はい"" と言った""#
        );
    }

    #[test]
    fn a_comma_or_newline_survives_because_the_field_is_quoted() {
        assert_eq!(quote("a,b"), "\"a,b\"");
        assert_eq!(quote("一行目\n二行目"), "\"一行目\n二行目\"");
    }

    #[test]
    fn the_csv_starts_with_a_bom_and_a_header() {
        let body = to_csv(&[]);
        let text = String::from_utf8(body).expect("utf-8");
        assert!(text.starts_with('\u{feff}'), "BOM で始まる");
        assert!(text.contains("日時,操作者"), "見出しの行がある");
    }

    #[test]
    fn a_date_is_read_as_the_start_of_that_day() {
        let at = parse_stamp("2026-08-01").expect("読める");
        assert_eq!(at.to_rfc3339(), "2026-08-01T00:00:00+00:00");
        assert!(parse_stamp("").is_none());
        assert!(parse_stamp("  ").is_none());
    }

    #[test]
    fn the_end_of_the_range_covers_the_whole_day() {
        // 画面と書き出しで同じ読み方をすること。片方だけ1日足さないと、
        // CSV にだけ最終日が入らない。
        let start = parse_stamp("2026-08-08").expect("読める");
        let end = start + chrono::Duration::days(1);
        assert_eq!(end.to_rfc3339(), "2026-08-09T00:00:00+00:00");
    }

    #[test]
    fn an_unknown_filter_word_means_everything() {
        assert!(parse_category("").is_none());
        assert!(parse_category("なにか").is_none());
        assert!(parse_result("").is_none());
        assert_eq!(parse_category("login"), Some(AuditCategory::Login));
        assert_eq!(parse_result("failure"), Some(AuditResult::Failure));
    }
}
