//! The HTTP-level authentication gate.
//!
//! The shell also refuses to draw itself without a session, but that decision
//! happens inside a streamed response — the status line has already gone out by
//! then, so it can only ask the router to navigate. A visitor with no script,
//! or one whose bundle has not loaded yet, would be left looking at a page they
//! are not entitled to.
//!
//! This middleware answers before rendering starts, so an unauthenticated
//! request gets a real `302`, and the address that was asked for is carried
//! along so the visitor lands back on it after signing in
//! (`design/screen_login.md` E-01-10). A temporary password is held to the same
//! rule: nothing but S-01-2 is reachable until it is replaced (E-01-14).

use axum::extract::Request;
use axum::http::{header, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use cobalt_core::ids::SessionId;
use cobalt_db::Db;

/// The login screen, the only page an anonymous visitor may see.
const LOGIN_PATH: &str = "/login";

/// Name of the session cookie, matching the one the server functions set.
const SESSION_COOKIE: &str = "cobalt_session";

/// Prefixes this gate does not judge: the server-function endpoints and the
/// data routes of the file and chat features (all of which authenticate
/// themselves, and refusing with a redirect would be wrong for a request the
/// browser makes in the background — a `fetch` would receive the login page
/// as if it were the answer), the compiled bundle, and the static assets.
///
/// `/chat/` and `/mail/` carry their trailing slash on purpose: the pages are
/// `/chat` and `/mail`, which do not match and stay gated.
const OPEN_PREFIXES: [&str; 11] = [
    // 生死確認と疎通確認。**セッションを持たない相手が叩く。** 関門に
    // judge させるとログイン画面へ 302 で流れ、probe は「異常」と読む
    //——実際にそうなった（配備報告 2026-09-09 F-03 の対応中に確認）。
    // **2本ある。片方だけ通すと同じ罠を半分だけ踏む**（改善計画 2026-09-10 型1）。
    // 何も明かさない：応答は `ok` か `unavailable` の一語だけ。
    "/healthz",
    "/readyz",
    "/api/",
    "/files/",
    "/audit/",
    "/chat/",
    "/mail/",
    "/attachments/",
    "/pkg/",
    "/favicon",
    // メディアサーバからの通知。セッションを持たない相手が叩くため、
    // ここでは通し、署名で確かめる（`design/09_runtime_spec.md` §6.2）。
    "/meeting/events",
];

/// Refuse an unauthenticated request to an application page.
pub async fn gate(db: Db, request: Request, next: Next) -> Response {
    let path = request.uri().path().to_string();
    if is_open(&path) {
        return next.run(request).await;
    }

    // Lift the cookie out before any await: the request itself is not `Sync`,
    // so it must not be held across one.
    let token = session_cookie(&request);
    let session = resolve_session(&db, token).await;
    match session {
        // Signed in, but a temporary password is in force: only S-01-2.
        Some(user) if path != LOGIN_PATH && must_change_password(&db, &user).await => {
            redirect_to_login(&path)
        }
        Some(_) => next.run(request).await,
        None if path == LOGIN_PATH => next.run(request).await,
        None => redirect_to_login(&path),
    }
}

/// Whether the path is served without checking for a session.
fn is_open(path: &str) -> bool {
    OPEN_PREFIXES.iter().any(|prefix| path.starts_with(prefix))
}

/// The session token carried by the request, if any.
fn session_cookie(request: &Request) -> Option<String> {
    let header = request
        .headers()
        .get(header::COOKIE)
        .and_then(|value| value.to_str().ok())?;
    header.split(';').find_map(|pair| {
        let (name, value) = pair.split_once('=')?;
        (name.trim() == SESSION_COOKIE).then(|| value.trim().to_string())
    })
}

/// The user behind a session token, if it is still valid.
async fn resolve_session(db: &Db, token: Option<String>) -> Option<cobalt_core::ids::UserId> {
    let id = SessionId::parse(&token?).ok()?;
    db.touch_valid_session(&id)
        .await
        .ok()
        .flatten()
        .map(|session| session.user)
}

/// Whether the user is still on a temporary password.
async fn must_change_password(db: &Db, user: &cobalt_core::ids::UserId) -> bool {
    db.find_credential(user)
        .await
        .ok()
        .flatten()
        .is_some_and(|credential| credential.must_change)
}

/// Send the visitor to S-01, remembering where they were headed.
fn redirect_to_login(path: &str) -> Response {
    let location = match safe_return_path(path) {
        Some(next) => format!("{LOGIN_PATH}?next={next}"),
        None => LOGIN_PATH.to_string(),
    };
    (StatusCode::FOUND, [(header::LOCATION, location)]).into_response()
}

/// The path to return to after signing in, or `None` when it is not worth
/// carrying.
///
/// Only plain paths are echoed back: cobalt's addresses are ASCII segments and
/// identifiers, so anything else is dropped rather than escaped. That keeps a
/// crafted address from being reflected into the redirect.
fn safe_return_path(path: &str) -> Option<String> {
    if path == "/" || path == LOGIN_PATH {
        return None;
    }
    let acceptable = path.starts_with('/')
        && !path.starts_with("//")
        && path.len() <= 256
        && path
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '/' | '-' | '_'));
    acceptable.then(|| path.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 生死確認と疎通確認は**2本とも**通す。
    ///
    /// 片方だけ通すと、そちらの probe だけが 302 でログイン画面へ流れ、
    /// 「異常」と読まれる（配備報告 F-03／改善計画 型1）。実際に一度
    /// 踏んでいるので、試験で留める。
    #[test]
    fn both_probes_answer_without_a_session() {
        assert!(is_open("/healthz"));
        assert!(is_open("/readyz"));
        // 画面は守られたまま。
        assert!(!is_open("/"));
    }

    #[test]
    fn assets_and_server_functions_pass_without_a_session() {
        assert!(is_open("/api/local_login12345"));
        assert!(is_open("/pkg/cobalt.wasm"));
        assert!(is_open("/favicon.svg"));
        assert!(!is_open("/"));
    }

    #[test]
    fn the_background_routes_answer_for_themselves_but_the_pages_do_not() {
        // These are asked for by script and must get a status, not a page.
        assert!(is_open("/files/download/NODE-4K7QX2M9"));
        assert!(is_open("/chat/stream"));
        assert!(is_open("/chat/attachment/NODE-4K7QX2M9"));
        assert!(is_open("/mail/attachment/MHDR-4K7QX2M9/0"));
        // The screens themselves stay behind the gate.
        assert!(!is_open("/chat"));
        assert!(!is_open("/mail"));
        assert!(!is_open("/storage"));
    }

    #[test]
    fn only_plain_internal_paths_are_carried_back() {
        assert_eq!(
            safe_return_path("/chat/SPACE-4K7QX2M9"),
            Some("/chat/SPACE-4K7QX2M9".to_string())
        );
        assert_eq!(safe_return_path("/"), None);
        assert_eq!(safe_return_path("/login"), None);
        // An absolute address elsewhere must never be reflected.
        assert_eq!(safe_return_path("//example.invalid/"), None);
        assert_eq!(safe_return_path("/chat?x=1"), None);
        assert_eq!(safe_return_path("/検索"), None);
    }
}
