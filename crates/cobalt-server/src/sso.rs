//! SSO の入口と戻り口（`design/screen_login.md` E-01-07〜E-01-09）.
//!
//! Two plain redirects. Everything that thinks is in
//! `cobalt_app::sso_service`; this file only turns a request into an origin,
//! a code and a state, and an answer into a redirect with or without the
//! session cookie. The paths sit under `/api/` so the gate lets them through
//! without a session — the whole point is that there is none yet.

use axum::extract::{Query, State};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use cobalt_app::sso_service::{self, Refused};
use cobalt_app::state::AppState;
use cobalt_core::models::auth::AuthMethod;
use serde::Deserialize;
use tracing::warn;

const SESSION_COOKIE: &str = "cobalt_session";

pub fn router(state: AppState) -> axum::Router<leptos::config::LeptosOptions> {
    use axum::routing::get;

    axum::Router::new()
        .route("/api/sso/start", get(start))
        .route("/api/sso/callback", get(callback))
        .with_state(state)
}

#[derive(Debug, Deserialize)]
struct StartQuery {
    #[serde(default)]
    next: Option<String>,
}

#[derive(Debug, Deserialize)]
struct CallbackQuery {
    #[serde(default)]
    code: Option<String>,
    #[serde(default)]
    state: Option<String>,
    #[serde(default)]
    error: Option<String>,
    #[serde(default)]
    error_description: Option<String>,
}

/// E-01-07: send the browser to the issuer.
async fn start(
    State(state): State<AppState>,
    Query(query): Query<StartQuery>,
    headers: HeaderMap,
) -> Response {
    let origin = origin_of(&headers);
    match sso_service::begin(&state, &origin, query.next).await {
        Ok(url) => redirect(&url),
        Err(refused) => back_to_login(&refused),
    }
}

/// E-01-08／E-01-09: take the issuer's answer.
async fn callback(
    State(state): State<AppState>,
    Query(query): Query<CallbackQuery>,
    headers: HeaderMap,
) -> Response {
    if let Some(error) = query.error {
        // 利用者が認証画面で取りやめたときもここに来る。騒がない。
        warn!(%error, description = query.error_description.as_deref().unwrap_or(""), "発行者がエラーを返しました");
        return back_to_login(&Refused::Failed(error));
    }
    let (Some(code), Some(login_state)) = (query.code, query.state) else {
        return back_to_login(&Refused::Failed("応答に必要な値がありません".to_string()));
    };
    let origin = origin_of(&headers);
    let address = client_address(&headers);

    match sso_service::finish(&state, &origin, &code, &login_state).await {
        Ok(arrived) => {
            let session = match state
                .db
                .create_session(
                    &arrived.user.id,
                    AuthMethod::Sso,
                    false,
                    address.clone(),
                    None,
                )
                .await
            {
                Ok(session) => session,
                Err(error) => {
                    warn!(%error, "SSO のセッションを作れませんでした");
                    return back_to_login(&Refused::Failed(error.to_string()));
                }
            };
            let _ = state
                .db
                .record_login_attempt(&arrived.identifier, Some(&arrived.user.id), true, address)
                .await;
            let cookie = format!(
                "{SESSION_COOKIE}={}; Path=/; HttpOnly; SameSite=Lax",
                session.id.as_str()
            );
            let mut response = redirect(&arrived.next);
            if let Ok(value) = HeaderValue::from_str(&cookie) {
                response.headers_mut().append(header::SET_COOKIE, value);
            }
            response
        }
        Err(refused) => {
            if let Refused::Unregistered { identifier } = &refused {
                let _ = state
                    .db
                    .record_login_attempt(identifier, None, false, address)
                    .await;
            }
            back_to_login(&refused)
        }
    }
}

/// The login screen, told what happened (`screen_login.md` §7 の文言はそちらで出す).
fn back_to_login(refused: &Refused) -> Response {
    let word = match refused {
        Refused::Unavailable => "unavailable",
        Refused::Unregistered { .. } => "unregistered",
        Refused::Failed(reason) => {
            warn!(%reason, "SSO でのログインに失敗しました");
            "failed"
        }
    };
    redirect(&format!("/login?sso={word}"))
}

fn redirect(to: &str) -> Response {
    match HeaderValue::from_str(to) {
        Ok(location) => (StatusCode::SEE_OTHER, [(header::LOCATION, location)]).into_response(),
        Err(_) => StatusCode::BAD_REQUEST.into_response(),
    }
}

/// `scheme://host` as the browser sees it, behind a proxy or not.
///
/// The issuer must be told exactly where to send the browser back, and it
/// compares the string. Behind the ingress the scheme arrives in
/// `x-forwarded-proto`; without one, loopback is http and anything else is
/// taken to be https (`design/05_non_functional.md` §6: TLS は前段で終端).
fn origin_of(headers: &HeaderMap) -> String {
    let host = headers
        .get("x-forwarded-host")
        .or_else(|| headers.get(header::HOST))
        .and_then(|value| value.to_str().ok())
        .map(|value| value.split(',').next().unwrap_or(value).trim().to_string())
        .unwrap_or_else(|| "localhost".to_string());
    let scheme = headers
        .get("x-forwarded-proto")
        .and_then(|value| value.to_str().ok())
        .map(|value| value.split(',').next().unwrap_or(value).trim().to_string())
        .unwrap_or_else(|| {
            if host.starts_with("127.0.0.1")
                || host.starts_with("localhost")
                || host.starts_with("[::1]")
            {
                "http".to_string()
            } else {
                "https".to_string()
            }
        });
    format!("{scheme}://{host}")
}

/// Where the browser connects from, as the login audit records it.
fn client_address(headers: &HeaderMap) -> Option<String> {
    for name in ["x-forwarded-for", "x-real-ip"] {
        if let Some(value) = headers.get(name).and_then(|value| value.to_str().ok()) {
            if let Some(first) = value.split(',').next() {
                let trimmed = first.trim();
                if !trimmed.is_empty() {
                    return Some(trimmed.to_string());
                }
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_origin_follows_the_proxy_headers() {
        let mut headers = HeaderMap::new();
        headers.insert(header::HOST, HeaderValue::from_static("cobalt.example.jp"));
        assert_eq!(origin_of(&headers), "https://cobalt.example.jp");
        headers.insert("x-forwarded-proto", HeaderValue::from_static("http"));
        assert_eq!(origin_of(&headers), "http://cobalt.example.jp");
    }

    #[test]
    fn loopback_is_plain_http() {
        let mut headers = HeaderMap::new();
        headers.insert(header::HOST, HeaderValue::from_static("127.0.0.1:3000"));
        assert_eq!(origin_of(&headers), "http://127.0.0.1:3000");
    }
}
