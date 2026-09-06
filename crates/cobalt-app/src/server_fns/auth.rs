//! Authentication server functions (F-01 / S-01).

use cobalt_core::models::auth::CurrentUser;
use leptos::prelude::*;
use serde::{Deserialize, Serialize};

/// How a login attempt came out, in the terms S-01 has to render
/// (`design/screen_login.md` §3).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum LoginResponse {
    /// Signed in. When `must_change` is set the UI must show S-01-2 and let
    /// nothing else through.
    Success { must_change: bool },
    /// 「ユーザIDまたはパスワードが正しくありません」. Which of the two was
    /// wrong is deliberately not said.
    Invalid,
    /// Locked out; `retry_after_seconds` feeds the remaining-time display.
    Locked { retry_after_seconds: i64 },
}

/// What S-01 needs before it draws itself.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LoginScreenInfo {
    /// Whether to draw the SSO button at all — it is hidden, not disabled,
    /// when SSO is off (`design/screen_login.md` §7).
    pub sso_enabled: bool,
    /// Minimum password length in force, quoted by the S-01-2 requirements.
    pub password_min_length: usize,
    /// The required character classes, already phrased.
    pub password_requirements: String,
}

/// The signed-in user, or `None` when the caller is anonymous.
#[server(GetCurrentUser, "/api")]
pub async fn get_current_user() -> Result<Option<CurrentUser>, ServerFnError> {
    use crate::server_fns::guard::{current_session, state};

    let Some(session) = current_session().await? else {
        return Ok(None);
    };
    match state()
        .db
        .current_user(&session.user, session.auth_method)
        .await
    {
        Ok(user) => Ok(Some(user)),
        // The session outlived its user (disabled and swept, say): treat the
        // caller as anonymous rather than failing the whole screen.
        Err(cobalt_db::DbError::NotFound) => Ok(None),
        Err(error) => Err(ServerFnError::new(error.to_string())),
    }
}

/// What the login screen must know before rendering.
#[server(GetLoginScreenInfo, "/api")]
pub async fn get_login_screen_info() -> Result<LoginScreenInfo, ServerFnError> {
    use crate::server_fns::guard::state;

    let setting = state()
        .db
        .system_setting()
        .await
        .map_err(|error| ServerFnError::new(error.to_string()))?;
    Ok(LoginScreenInfo {
        sso_enabled: setting.sso_enabled,
        password_min_length: setting.password_min_length,
        password_requirements: setting.password_require.describe(),
    })
}

/// Sign in with a local password (`design/screen_login.md` E-01-02).
#[server(LocalLogin, "/api")]
pub async fn local_login(
    identifier: String,
    password: String,
    persistent: bool,
) -> Result<LoginResponse, ServerFnError> {
    use crate::server_fns::guard::state;
    use crate::server_fns::guard::{client_address, cookies, SESSION_COOKIE};
    use cobalt_core::models::auth::AuthMethod;
    use cobalt_db::LoginOutcome;
    use tower_cookies::{cookie::SameSite, Cookie};

    let state = state();
    let address = client_address().await;
    let outcome = state
        .db
        .attempt_local_login(identifier.trim(), &password)
        .await
        .map_err(|error| ServerFnError::new(error.to_string()))?;

    match outcome {
        LoginOutcome::Invalid => {
            state
                .db
                .record_login_attempt(identifier.trim(), None, false, address)
                .await
                .map_err(|error| ServerFnError::new(error.to_string()))?;
            Ok(LoginResponse::Invalid)
        }
        LoginOutcome::Locked { until } => {
            state
                .db
                .record_login_attempt(identifier.trim(), None, false, address)
                .await
                .map_err(|error| ServerFnError::new(error.to_string()))?;
            let remaining = (until - chrono::Utc::now()).num_seconds().max(0);
            Ok(LoginResponse::Locked {
                retry_after_seconds: remaining,
            })
        }
        LoginOutcome::Success { user, must_change } => {
            let session = state
                .db
                .create_session(
                    &user.id,
                    AuthMethod::Local,
                    persistent,
                    address.clone(),
                    None,
                )
                .await
                .map_err(|error| ServerFnError::new(error.to_string()))?;
            state
                .db
                .record_login_attempt(identifier.trim(), Some(&user.id), true, address)
                .await
                .map_err(|error| ServerFnError::new(error.to_string()))?;

            // The cookie outlives the browser session only when the user asked
            // to stay signed in; otherwise it is a session cookie, which suits
            // the shared terminals the default-off setting is meant for.
            let mut builder = Cookie::build((SESSION_COOKIE, session.id.into_string()))
                .path("/")
                .http_only(true)
                .same_site(SameSite::Lax);
            if persistent {
                let seconds = (session.expires_at - session.issued_at)
                    .num_seconds()
                    .max(0);
                builder = builder.max_age(tower_cookies::cookie::time::Duration::seconds(seconds));
            }
            cookies().await?.add(builder.into());

            Ok(LoginResponse::Success { must_change })
        }
    }
}

/// Complete the forced password change of S-01-2
/// (`design/screen_login.md` E-01-12).
///
/// On success every other session of this user is dropped, as
/// `design/09_runtime_spec.md` §9 requires.
#[server(ChangeOwnPassword, "/api")]
pub async fn change_own_password(
    new_password: String,
    confirmation: String,
) -> Result<(), ServerFnError> {
    use crate::server_fns::guard::{require_session, state};
    use cobalt_core::models::common::ActorRef;
    use cobalt_core::models::system::AuditCategory;
    use cobalt_core::password::{check_confirmation, check_password};
    use cobalt_db::NewAuditEntry;

    let session = require_session().await?;
    let state = state();
    let setting = state
        .db
        .system_setting()
        .await
        .map_err(|error| ServerFnError::new(error.to_string()))?;

    check_confirmation("new_password", &new_password, &confirmation)
        .map_err(|error| ServerFnError::new(error.to_string()))?;
    check_password(
        "new_password",
        &new_password,
        setting.password_min_length,
        &setting.password_require,
    )
    .map_err(|error| ServerFnError::new(error.to_string()))?;

    if state
        .db
        .password_matches(&session.user, &new_password)
        .await
        .map_err(|error| ServerFnError::new(error.to_string()))?
    {
        return Err(ServerFnError::new(
            cobalt_core::messages::PASSWORD_UNCHANGED,
        ));
    }

    let actor = ActorRef::User(session.user.clone());
    state
        .db
        .set_password(&session.user, &new_password, false, actor)
        .await
        .map_err(|error| ServerFnError::new(error.to_string()))?;
    // This device keeps its session; every other one is dropped.
    state
        .db
        .delete_sessions_of_user(&session.user, Some(&session.id))
        .await
        .map_err(|error| ServerFnError::new(error.to_string()))?;

    let label = state
        .db
        .find_user(&session.user)
        .await
        .ok()
        .flatten()
        .map(|user| user.display_name())
        .unwrap_or_else(|| session.user.to_string());
    state
        .db
        .append_audit(
            NewAuditEntry::success(AuditCategory::User, "change_password", label)
                .by(session.user.clone())
                .on("user", session.user.as_str(), session.user.as_str()),
        )
        .await
        .map_err(|error| ServerFnError::new(error.to_string()))?;

    Ok(())
}

/// Sign out (`design/screen_common.md` E-00-04).
#[server(Logout, "/api")]
pub async fn logout() -> Result<(), ServerFnError> {
    use crate::server_fns::guard::{cookies, current_session, state, SESSION_COOKIE};
    use tower_cookies::Cookie;

    if let Some(session) = current_session().await? {
        state()
            .db
            .delete_session(&session.id)
            .await
            .map_err(|error| ServerFnError::new(error.to_string()))?;
    }
    let jar = cookies().await?;
    jar.remove(Cookie::build(SESSION_COOKIE).path("/").into());
    Ok(())
}
