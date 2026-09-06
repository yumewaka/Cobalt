//! Re-establishing the caller on the server side (SSR only).
//!
//! Every server function starts here. The session cookie is looked up against
//! the database on each call, so disabling a user or changing a password takes
//! effect on their very next request
//! (`design/09_runtime_spec.md` §9).

use cobalt_core::messages;
use cobalt_core::models::auth::Session;
use leptos::prelude::*;
use tower_cookies::Cookies;

use crate::state::AppState;

/// Name of the session cookie. `HttpOnly`, so script cannot read it.
pub const SESSION_COOKIE: &str = "cobalt_session";

/// The server's state: database, encryption key, storage root.
pub fn state() -> &'static AppState {
    crate::state::current()
}

/// The request's cookie jar.
///
/// # Errors
/// [`ServerFnError`] when the cookie layer is missing from the request.
pub async fn cookies() -> Result<Cookies, ServerFnError> {
    leptos_axum::extract::<Cookies>()
        .await
        .map_err(|error| ServerFnError::new(format!("cookie extract failed: {error}")))
}

/// The caller's live session, or `None` when they are not signed in.
///
/// # Errors
/// [`ServerFnError`] when the session cannot be looked up.
pub async fn current_session() -> Result<Option<Session>, ServerFnError> {
    let jar = cookies().await?;
    let Some(cookie) = jar.get(SESSION_COOKIE) else {
        return Ok(None);
    };
    let Ok(id) = cobalt_core::ids::SessionId::parse(cookie.value()) else {
        return Ok(None);
    };
    state()
        .db
        .touch_valid_session(&id)
        .await
        .map_err(|error| ServerFnError::new(format!("session lookup failed: {error}")))
}

/// The caller's live session, refusing an anonymous caller.
///
/// # Errors
/// [`ServerFnError`] carrying 「セッションの有効期限が切れました。…」 when there
/// is no valid session, which the UI turns into a return to S-01.
pub async fn require_session() -> Result<Session, ServerFnError> {
    current_session()
        .await?
        .ok_or_else(|| ServerFnError::new(messages::SESSION_EXPIRED))
}

/// The caller's permission snapshot (`design/08_authz.md`).
///
/// # Errors
/// [`ServerFnError`] when there is no valid session or the snapshot cannot be
/// built.
pub async fn require_context() -> Result<cobalt_core::authz::AuthContext, ServerFnError> {
    let session = require_session().await?;
    state()
        .db
        .auth_context(&session.user)
        .await
        .map_err(|error| ServerFnError::new(error.to_string()))
}

/// The address the request came from, for the audit log.
///
/// Behind the reverse proxy that terminates TLS
/// (`design/05_non_functional.md` §6.1) the socket address is the proxy's, so
/// the forwarded header is preferred when present.
pub async fn client_address() -> Option<String> {
    use axum::http::HeaderMap;

    let headers = leptos_axum::extract::<HeaderMap>().await.ok()?;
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

/// Turn a refusal into the wording the screens use, without disclosing whether
/// the target exists (`design/08_authz.md` §11).
pub fn forbidden() -> ServerFnError {
    ServerFnError::new(messages::OPERATION_FORBIDDEN)
}
