//! 個人設定（S-13）のうち、プロフィール（S-13-1）・ログインとセキュリティ
//! （S-13-2）・表示設定（S-13-5）.
//!
//! S-13-3 lives in `mail.rs` and S-13-4 in `notifications.rs`, with the
//! feature that owns the data. What is here belongs to the person alone, so
//! every function works on the caller's own record and nothing else: there is
//! no `user_id` argument to get wrong.

use leptos::prelude::*;

use crate::server_fns::views::{DisplaySettingsView, SecurityInfoView, UserDetail};

/// S-13-1: the caller's own record, as S-04 would show it.
#[server(GetOwnProfile, "/api")]
pub async fn get_own_profile() -> Result<UserDetail, ServerFnError> {
    use crate::server_fns::guard::require_session;

    let session = require_session().await?;
    crate::server_fns::users::get_user_detail(session.user.as_str().to_string()).await
}

/// E-13-01 / E-13-02: the person's own name, title, mail address and 付加情報.
///
/// Affiliations and grants are not offered — they are changed in S-03 / S-04
/// by someone with authority (`design/screen_account.md` §7).
#[server(UpdateOwnProfile, "/api")]
pub async fn update_own_profile(
    family_name: String,
    given_name: String,
    title: String,
    email: String,
    extra_info: String,
) -> Result<(), ServerFnError> {
    use crate::server_fns::guard::{forbidden, require_session, state};
    use crate::server_fns::support::{to_domain_error, to_server_error};
    use crate::server_fns::users::validate_name_part;
    use chrono::Utc;
    use cobalt_core::models::common::ActorRef;
    use cobalt_core::models::system::AuditCategory;
    use cobalt_core::validation::{validate_email, validate_extra_info, validate_optional_text};
    use cobalt_db::NewAuditEntry;

    let session = require_session().await?;
    let db = &state().db;
    let mut user = db
        .find_user(&session.user)
        .await
        .map_err(to_server_error)?
        .ok_or_else(forbidden)?;

    user.family_name = validate_name_part("姓", &family_name)?;
    user.given_name = validate_name_part("名", &given_name)?;
    user.title = validate_optional_text(
        "title",
        Some(&title),
        50,
        "肩書は50文字以内で入力してください",
    )
    .map_err(to_domain_error)?;
    user.email = validate_email("email", &email).map_err(to_domain_error)?;
    user.extra_info =
        validate_extra_info("extra_info", Some(&extra_info)).map_err(to_domain_error)?;
    user.meta
        .touch(ActorRef::User(session.user.clone()), Utc::now());
    // 一意性は保存側が見る（`user_email` の UNIQUE 索引）。重複なら
    // 「このメールアドレスは既に登録されています」で返る（§5）。
    db.save_user(&user).await.map_err(to_server_error)?;

    db.append_audit(
        NewAuditEntry::success(AuditCategory::User, "update_profile", user.display_name())
            .by(session.user.clone())
            .on("user", user.id.as_str(), user.display_name()),
    )
    .await
    .map_err(to_server_error)?;
    Ok(())
}

/// S-13-2 in one read: the password policy, how the caller signed in, and the
/// devices currently signed in (C-13-06〜C-13-08).
#[server(GetSecurityInfo, "/api")]
pub async fn get_security_info() -> Result<SecurityInfoView, ServerFnError> {
    use crate::server_fns::guard::{require_session, state};
    use crate::server_fns::support::{format_timestamp, to_server_error};
    // 本体の中でしか使わないので、WASM 側で「未使用」にならないようここで引く。
    use crate::server_fns::views::SessionRow;
    use cobalt_core::models::auth::AuthMethod;

    let session = require_session().await?;
    let db = &state().db;
    let setting = db.system_setting().await.map_err(to_server_error)?;
    let has_local_credential = db
        .find_credential(&session.user)
        .await
        .map_err(to_server_error)?
        .is_some();

    let now = chrono::Utc::now();
    let sessions = db
        .list_sessions_of_user(&session.user)
        .await
        .map_err(to_server_error)?
        .into_iter()
        // 期限切れは定期処理が消すまで残っていることがある。見せない。
        .filter(|row| row.is_valid_at(now))
        .map(|row| SessionRow {
            id: row.id.as_str().to_string(),
            label: row.client_label.clone().unwrap_or_else(|| {
                match row.auth_method {
                    AuthMethod::Local => "ブラウザ（ローカル認証）",
                    AuthMethod::Sso => "ブラウザ（SSO）",
                }
                .to_string()
            }),
            remote_addr: row.remote_addr.clone().unwrap_or_default(),
            issued_label: format_timestamp(row.issued_at),
            last_seen_label: format_timestamp(row.last_seen_at),
            persistent: row.persistent,
            is_current: row.id == session.id,
        })
        .collect();

    Ok(SecurityInfoView {
        password_min_length: setting.password_min_length,
        password_requirements: setting.password_require.describe(),
        sso_enabled: setting.sso_enabled,
        signed_in_with_sso: session.auth_method == AuthMethod::Sso,
        has_local_credential,
        sessions,
    })
}

/// E-13-04〜E-13-06: change one's password, knowing the current one.
///
/// Differs from `change_own_password` (S-01-2) in asking for the current
/// password first: there the person has just proven it at the door, here
/// they may have walked away from an unlocked screen. On success every other
/// session is dropped, this device keeps its own (`09_runtime_spec.md` §9).
#[server(ChangePasswordWithCurrent, "/api")]
pub async fn change_password_with_current(
    current_password: String,
    new_password: String,
    confirmation: String,
) -> Result<(), ServerFnError> {
    use crate::server_fns::guard::{require_session, state};
    use crate::server_fns::support::{to_domain_error, to_server_error};
    use cobalt_core::messages;
    use cobalt_core::models::common::ActorRef;
    use cobalt_core::models::system::AuditCategory;
    use cobalt_core::password::{check_confirmation, check_password, check_password_changed};
    use cobalt_db::NewAuditEntry;

    let session = require_session().await?;
    let db = &state().db;

    // 現在のものを先に確かめる。要件の検査より前に出さないと、「新しい
    // パスワードが短い」と言われて直した後で「現在のが違う」と言われる。
    if !db
        .password_matches(&session.user, &current_password)
        .await
        .map_err(to_server_error)?
    {
        return Err(ServerFnError::new(messages::CURRENT_PASSWORD_WRONG));
    }

    let setting = db.system_setting().await.map_err(to_server_error)?;
    check_confirmation("new_password", &new_password, &confirmation).map_err(to_domain_error)?;
    check_password(
        "new_password",
        &new_password,
        setting.password_min_length,
        &setting.password_require,
    )
    .map_err(to_domain_error)?;
    check_password_changed("new_password", &current_password, &new_password)
        .map_err(to_domain_error)?;

    let actor = ActorRef::User(session.user.clone());
    db.set_password(&session.user, &new_password, false, actor)
        .await
        .map_err(to_server_error)?;
    db.delete_sessions_of_user(&session.user, Some(&session.id))
        .await
        .map_err(to_server_error)?;

    let label = db
        .find_user(&session.user)
        .await
        .map_err(to_server_error)?
        .map(|user| user.display_name())
        .unwrap_or_else(|| session.user.to_string());
    db.append_audit(
        NewAuditEntry::success(AuditCategory::User, "change_password", label)
            .by(session.user.clone())
            .on("user", session.user.as_str(), session.user.as_str()),
    )
    .await
    .map_err(to_server_error)?;
    Ok(())
}

/// E-13-07: sign one other device out.
///
/// The current device is refused — that is what ログアウト is for, and
/// dropping the session that carries this very request would leave the
/// screen looking signed in while it no longer is.
#[server(RevokeMySession, "/api")]
pub async fn revoke_my_session(session_id: String) -> Result<(), ServerFnError> {
    use crate::server_fns::guard::{forbidden, require_session, state};
    use crate::server_fns::support::{parse_id, to_server_error};
    use cobalt_core::ids::SessionId;
    use cobalt_core::models::system::AuditCategory;
    use cobalt_db::NewAuditEntry;

    let session = require_session().await?;
    let db = &state().db;
    let id = parse_id(&session_id, SessionId::parse)?;
    if id == session.id {
        return Err(ServerFnError::new(
            "この端末のセッションは無効化できません。ログアウトを使ってください",
        ));
    }
    // 本人のものでなければ、あることも教えない。
    let mine = db
        .list_sessions_of_user(&session.user)
        .await
        .map_err(to_server_error)?;
    if !mine.iter().any(|row| row.id == id) {
        return Err(forbidden());
    }
    db.delete_session(&id).await.map_err(to_server_error)?;

    let label = db
        .find_user(&session.user)
        .await
        .map_err(to_server_error)?
        .map(|user| user.display_name())
        .unwrap_or_else(|| session.user.to_string());
    db.append_audit(
        NewAuditEntry::success(AuditCategory::User, "revoke_session", label)
            .by(session.user.clone())
            .on("session", id.as_str(), id.as_str()),
    )
    .await
    .map_err(to_server_error)?;
    Ok(())
}

/// S-13-5: theme, density and the first day of the week.
#[server(GetDisplaySettings, "/api")]
pub async fn get_display_settings() -> Result<DisplaySettingsView, ServerFnError> {
    use crate::server_fns::guard::{require_session, state};
    use crate::server_fns::support::to_server_error;

    let session = require_session().await?;
    let preference = state()
        .db
        .notification_preference(&session.user)
        .await
        .map_err(to_server_error)?;
    Ok(DisplaySettingsView {
        theme: preference.theme.as_key().to_string(),
        density: preference.density.as_key().to_string(),
        week_start: preference.week_start.as_key().to_string(),
    })
}

/// E-13-17 / E-13-18: saved the moment a choice changes; there is no 保存.
///
/// The three arrive as the keys the enums serialise to (`system` / `light` /
/// `dark`, `normal` / `compact`, `sunday` / `monday`), so the screen and the
/// store cannot drift apart on spelling.
#[server(SaveDisplaySettings, "/api")]
pub async fn save_display_settings(
    theme: String,
    density: String,
    week_start: String,
) -> Result<(), ServerFnError> {
    use crate::server_fns::guard::{require_session, state};
    use crate::server_fns::support::to_server_error;
    use cobalt_core::models::notification::{Density, Theme, WeekStart};

    let session = require_session().await?;
    let db = &state().db;
    let unknown = || ServerFnError::new("表示設定の値が正しくありません");
    let theme = Theme::from_key(&theme).ok_or_else(unknown)?;
    let density = Density::from_key(&density).ok_or_else(unknown)?;
    let week_start = WeekStart::from_key(&week_start).ok_or_else(unknown)?;

    let mut preference = db
        .notification_preference(&session.user)
        .await
        .map_err(to_server_error)?;
    preference.theme = theme;
    preference.density = density;
    preference.week_start = week_start;
    db.save_notification_preference(&preference)
        .await
        .map_err(to_server_error)?;
    Ok(())
}
