//! システム設定（F-14, screen S-14）.
//!
//! Two rules run through the whole module.
//!
//! The first is that only the 「管理者」 organization gets here
//! (`design/08_authz.md` §2.1). The screen is hidden from everyone else, but
//! the check that matters is this one — the UI is an aid, not a gate
//! (`design/05_non_functional.md` §6.3).
//!
//! The second is that the three secrets — the SSO client secret, the SMTP
//! password and the push keys — travel **inwards only**. What comes back is a
//! flag saying one is stored, so an empty box on the screen can mean 「変えない」
//! without the screen ever having held the value (§7). It is the same rule the
//! mail account settings follow (S-13-3).

use leptos::prelude::*;

use crate::server_fns::views::{ProbeResult, SettingsView};

/// Fraction of the volume in use before the state line warns (§3 容量逼迫).
///
/// `design/05_non_functional.md` leaves the threshold open; nine tenths is
/// where a disk starts to behave differently and where an operator still has
/// room to act.
#[cfg(feature = "ssr")]
const CAPACITY_WARN_AT: f64 = 0.9;

/// Everything S-14 draws.
#[server(GetSettings, "/api")]
pub async fn get_settings() -> Result<SettingsView, ServerFnError> {
    use crate::server_fns::guard::{forbidden, require_context, state};
    use crate::server_fns::support::{actor_label, to_server_error};
    use cobalt_core::authz::can_administer_system;

    let context = require_context().await?;
    if !can_administer_system(&context) {
        return Err(forbidden());
    }
    let app = state();
    let setting = app.db.system_setting().await.map_err(to_server_error)?;

    let storage_state = describe_storage(app, &setting).await;
    let updated_by = match &setting.meta.updated_by {
        cobalt_core::models::common::ActorRef::User(user) => {
            actor_label(&app.db, user).await.unwrap_or_default()
        }
        cobalt_core::models::common::ActorRef::System => "システム".to_string(),
    };

    Ok(SettingsView {
        storage_root_path: setting.storage_root_path.clone().unwrap_or_default(),
        storage_state,
        max_file_size_gb: setting.max_file_size_gb,
        default_org_quota_gb: setting.default_org_quota_gb,

        sso_enabled: setting.sso_enabled,
        sso_issuer_url: setting.sso_issuer_url.clone().unwrap_or_default(),
        sso_client_id: setting.sso_client_id.clone().unwrap_or_default(),
        sso_client_secret_stored: setting.sso_client_secret_enc.is_some(),
        sso_match_key: setting
            .sso_match_key
            .map(match_key_word)
            .unwrap_or_default(),
        redirect_uri: redirect_uri(),
        password_min_length: setting.password_min_length as u32,
        password_require_upper: setting.password_require.uppercase,
        password_require_lower: setting.password_require.lowercase,
        password_require_digit: setting.password_require.digit,
        password_require_symbol: setting.password_require.symbol,
        session_hours: setting.session_hours,
        session_persistent_days: setting.session_persistent_days,
        login_attempt_limit: setting.login_attempt_limit,
        login_lock_minutes: setting.login_lock_minutes,

        smtp_enabled: setting.smtp.is_some(),
        smtp_host: setting
            .smtp
            .as_ref()
            .map(|smtp| smtp.host.clone())
            .unwrap_or_default(),
        smtp_port: setting.smtp.as_ref().map_or(587, |smtp| smtp.port),
        smtp_encryption: setting.smtp.as_ref().map_or_else(
            || "starttls".to_string(),
            |smtp| encryption_word(smtp.encryption),
        ),
        smtp_username: setting
            .smtp
            .as_ref()
            .map(|smtp| smtp.username.clone())
            .unwrap_or_default(),
        smtp_password_stored: setting.smtp.is_some(),
        smtp_from_address: setting.smtp_from_address.clone().unwrap_or_default(),
        push_keys_stored: setting.push_keys_enc.is_some(),
        push_public_key: crate::push_service::public_key(&app.db, &app.cipher)
            .await
            .unwrap_or_default(),

        media_server_url: setting.media_server_url.clone().unwrap_or_default(),
        media_server_api_key: setting.media_server_api_key.clone().unwrap_or_default(),
        media_server_secret_stored: setting.media_server_secret_enc.is_some(),
        turn_endpoints: setting
            .turn_endpoints
            .iter()
            .map(|endpoint| endpoint.url.clone())
            .collect(),
        // 秘密は読み戻さない。「保存済み」かどうかだけを伝える（05 §6.1）。
        turn_secret_stored: setting.turn_secret_enc.is_some(),
        credential_ttl_hours: setting
            .media_credential_ttl_hours
            .unwrap_or(cobalt_core::settings::DEFAULT_CREDENTIAL_TTL_HOURS),
        recording_enabled: setting.recording_enabled,
        recording_retention_days: setting.recording_retention_days.unwrap_or(0),
        recording_egress_path: setting.recording_egress_path.clone().unwrap_or_default(),
        recording_exchange_path: setting.recording_exchange_path.clone().unwrap_or_default(),

        backup_path: setting.backup_path.clone().unwrap_or_default(),
        setup_completed: setting.setup_completed,
        updated_by,
        updated_at: setting.meta.updated_at.to_rfc3339(),
    })
}

/// Save the storage view (S-14-1, E-14-01).
///
/// The path is probed before it is stored: E-14-02 requires a refusal rather
/// than a setting nobody can use. On success the existing organizations get
/// their directories, which is what E-14-01 means by 「無ければ作成する」.
#[server(SaveStorageSettings, "/api")]
pub async fn save_storage_settings(
    storage_root_path: String,
    max_file_size_gb: u32,
    default_org_quota_gb: u32,
) -> Result<(), ServerFnError> {
    use crate::server_fns::guard::{forbidden, require_context, require_session, state};
    use crate::server_fns::support::{actor_label, to_domain_error, to_server_error};
    use cobalt_core::authz::can_administer_system;
    use cobalt_core::settings::{validate_storage, StorageSettings};
    use cobalt_storage::{RootStatus, StorageRoot};

    let session = require_session().await?;
    let context = require_context().await?;
    if !can_administer_system(&context) {
        return Err(forbidden());
    }
    let app = state();

    let wanted = StorageSettings {
        storage_root_path: storage_root_path.trim().to_string(),
        max_file_size_gb,
        default_org_quota_gb,
    };
    validate_storage(&wanted).map_err(to_domain_error)?;

    // 書けないところを設定に残さない（E-14-02）。
    let root = StorageRoot::new(&wanted.storage_root_path);
    if let RootStatus::Unavailable { reason } = root.probe().await {
        tracing::warn!(%reason, "ストレージrootを検査できません");
        return Err(ServerFnError::new(cobalt_core::messages::PATH_NOT_WRITABLE));
    }

    let actor = cobalt_core::models::common::ActorRef::User(session.user.clone());
    app.db
        .update_system_setting(actor, |setting| {
            setting.storage_root_path = Some(wanted.storage_root_path.clone());
            setting.max_file_size_gb = wanted.max_file_size_gb;
            setting.default_org_quota_gb = wanted.default_org_quota_gb;
            // root が入った時点で、ファイルを扱う機能が動き出す（§1.2）。
            setting.setup_completed = true;
        })
        .await
        .map_err(to_server_error)?;

    // 走っているプロセスにも反映する。再起動を待たせない。
    app.adopt_storage(root.clone()).await;
    // 既存組織のディレクトリを揃える（E-14-01）。個々の失敗は中で記録して
    // 跨ぐ——1組織が書けないことで、保存できた設定まで無かったことにしない。
    crate::storage_service::reconcile(&app.db, &root).await;

    let label = actor_label(&app.db, &session.user).await?;
    audit(&app.db, &session.user, &label, "update", "storage").await;
    Ok(())
}

/// Save the authentication view (S-14-2, E-14-06・E-14-08・E-14-09).
#[server(SaveAuthSettings, "/api")]
#[allow(clippy::too_many_arguments)]
pub async fn save_auth_settings(
    sso_enabled: bool,
    sso_issuer_url: String,
    sso_client_id: String,
    sso_client_secret: String,
    sso_match_key: String,
    password_min_length: u32,
    password_require_upper: bool,
    password_require_lower: bool,
    password_require_digit: bool,
    password_require_symbol: bool,
    session_hours: u32,
    session_persistent_days: u32,
    login_attempt_limit: u32,
    login_lock_minutes: u32,
) -> Result<(), ServerFnError> {
    use crate::server_fns::guard::{forbidden, require_context, require_session, state};
    use crate::server_fns::support::{actor_label, to_domain_error, to_server_error};
    use cobalt_core::authz::can_administer_system;
    use cobalt_core::settings::{validate_auth, AuthSettings};

    let session = require_session().await?;
    let context = require_context().await?;
    if !can_administer_system(&context) {
        return Err(forbidden());
    }
    let app = state();
    let current = app.db.system_setting().await.map_err(to_server_error)?;

    let typed = (!sso_client_secret.trim().is_empty()).then(|| sso_client_secret.clone());
    let wanted = AuthSettings {
        sso_enabled,
        sso_issuer_url: sso_issuer_url.trim().to_string(),
        sso_client_id: sso_client_id.trim().to_string(),
        sso_client_secret: typed.clone(),
        sso_match_key: parse_match_key(&sso_match_key),
        password_min_length: password_min_length as usize,
        session_hours,
        session_persistent_days,
        login_attempt_limit,
    };
    validate_auth(&wanted, current.sso_client_secret_enc.is_some()).map_err(to_domain_error)?;

    // 入力されたときだけ差し替える。空欄は「変えない」（§7）。
    let sealed = match typed {
        Some(secret) => Some(app.cipher.seal(&secret).map_err(to_server_error)?),
        None => None,
    };

    let actor = cobalt_core::models::common::ActorRef::User(session.user.clone());
    app.db
        .update_system_setting(actor, |setting| {
            setting.sso_enabled = wanted.sso_enabled;
            setting.sso_issuer_url = non_empty(&wanted.sso_issuer_url);
            setting.sso_client_id = non_empty(&wanted.sso_client_id);
            setting.sso_match_key = wanted.sso_match_key;
            if let Some(sealed) = sealed {
                setting.sso_client_secret_enc = Some(sealed);
            }
            setting.password_min_length = wanted.password_min_length;
            setting.password_require.uppercase = password_require_upper;
            setting.password_require.lowercase = password_require_lower;
            setting.password_require.digit = password_require_digit;
            setting.password_require.symbol = password_require_symbol;
            setting.session_hours = wanted.session_hours;
            setting.session_persistent_days = wanted.session_persistent_days;
            setting.login_attempt_limit = wanted.login_attempt_limit;
            setting.login_lock_minutes = login_lock_minutes;
        })
        .await
        .map_err(to_server_error)?;

    let label = actor_label(&app.db, &session.user).await?;
    audit(&app.db, &session.user, &label, "update", "auth").await;
    Ok(())
}

/// Save the mail-and-push view (S-14-3, E-14-11・E-14-12).
///
/// Named for what it configures rather than for the screen's title: the
/// per-user notification preferences of S-13-4 are a different thing with a
/// different owner, and two server functions called the same would be read as
/// one.
#[server(SaveDeliverySettings, "/api")]
#[allow(clippy::too_many_arguments)]
pub async fn save_delivery_settings(
    smtp_enabled: bool,
    smtp_host: String,
    smtp_port: u16,
    smtp_encryption: String,
    smtp_username: String,
    smtp_password: String,
    smtp_from_address: String,
    push_keys: String,
) -> Result<(), ServerFnError> {
    use crate::server_fns::guard::{forbidden, require_context, require_session, state};
    use crate::server_fns::support::{actor_label, to_domain_error, to_server_error};
    use cobalt_core::authz::can_administer_system;
    use cobalt_core::models::common::{MailProtocol, MailServerConfig};
    use cobalt_core::settings::{validate_notification, NotificationSettings};

    let session = require_session().await?;
    let context = require_context().await?;
    if !can_administer_system(&context) {
        return Err(forbidden());
    }
    let app = state();
    let current = app.db.system_setting().await.map_err(to_server_error)?;

    let wanted = NotificationSettings {
        smtp_enabled,
        smtp_host: smtp_host.trim().to_string(),
        smtp_port,
        smtp_from_address: smtp_from_address.trim().to_string(),
    };
    validate_notification(&wanted).map_err(to_domain_error)?;

    // 空欄は「変えない」。既に無いなら、そのとき初めて要る。
    let kept = current.smtp.as_ref().map(|smtp| smtp.password_enc.clone());
    let password = if smtp_password.trim().is_empty() {
        kept
    } else {
        Some(app.cipher.seal(&smtp_password).map_err(to_server_error)?)
    };
    let sealed_push = (!push_keys.trim().is_empty())
        .then(|| app.cipher.seal(&push_keys))
        .transpose()
        .map_err(to_server_error)?;

    let smtp = if wanted.smtp_enabled {
        let Some(password_enc) = password else {
            return Err(ServerFnError::new(
                "SMTP のパスワードを入力してください".to_string(),
            ));
        };
        Some(MailServerConfig {
            protocol: MailProtocol::Smtp,
            host: wanted.smtp_host.clone(),
            port: wanted.smtp_port,
            encryption: parse_encryption(&smtp_encryption),
            username: smtp_username.trim().to_string(),
            password_enc,
        })
    } else {
        None
    };

    let actor = cobalt_core::models::common::ActorRef::User(session.user.clone());
    app.db
        .update_system_setting(actor, |setting| {
            setting.smtp = smtp;
            setting.smtp_from_address = non_empty(&wanted.smtp_from_address);
            if let Some(sealed) = sealed_push {
                setting.push_keys_enc = Some(sealed);
            }
        })
        .await
        .map_err(to_server_error)?;

    let label = actor_label(&app.db, &session.user).await?;
    audit(&app.db, &session.user, &label, "update", "notification").await;
    Ok(())
}

/// Save the meeting view (S-14-4, E-14-14).
#[server(SaveMeetingSettings, "/api")]
pub async fn save_meeting_settings(
    media_server_url: String,
    media_server_api_key: String,
    media_server_secret: String,
    recording_enabled: bool,
    recording_retention_days: u32,
    recording_egress_path: String,
    recording_exchange_path: String,
) -> Result<(), ServerFnError> {
    use crate::server_fns::guard::{forbidden, require_context, require_session, state};
    use crate::server_fns::support::{actor_label, to_server_error};
    use cobalt_core::authz::can_administer_system;

    let session = require_session().await?;
    let context = require_context().await?;
    if !can_administer_system(&context) {
        return Err(forbidden());
    }
    let app = state();

    let sealed = (!media_server_secret.trim().is_empty())
        .then(|| app.cipher.seal(&media_server_secret))
        .transpose()
        .map_err(to_server_error)?;

    let actor = cobalt_core::models::common::ActorRef::User(session.user.clone());
    app.db
        .update_system_setting(actor, |setting| {
            setting.media_server_url = non_empty(media_server_url.trim());
            setting.media_server_api_key = non_empty(media_server_api_key.trim());
            if let Some(sealed) = sealed {
                setting.media_server_secret_enc = Some(sealed);
            }
            setting.recording_enabled = recording_enabled;
            // 0 は無期限。持たない形で書く（07 §9.4）。
            setting.recording_retention_days =
                (recording_retention_days > 0).then_some(recording_retention_days);
            setting.recording_egress_path = non_empty(recording_egress_path.trim());
            setting.recording_exchange_path = non_empty(recording_exchange_path.trim());
        })
        .await
        .map_err(to_server_error)?;

    let label = actor_label(&app.db, &session.user).await?;
    audit(&app.db, &session.user, &label, "update", "meeting").await;
    Ok(())
}

/// Try the SMTP settings by sending a test message to the operator (E-14-10).
///
/// Sent to whoever pressed the button, never to an address they typed: a test
/// that can be aimed anywhere is a way to send mail through somebody else's
/// server.
#[server(TestSmtpSettings, "/api")]
pub async fn test_smtp_settings() -> Result<ProbeResult, ServerFnError> {
    use crate::server_fns::guard::{forbidden, require_context, require_session, state};
    use crate::server_fns::support::to_server_error;
    use cobalt_core::authz::can_administer_system;

    let session = require_session().await?;
    let context = require_context().await?;
    if !can_administer_system(&context) {
        return Err(forbidden());
    }
    let app = state();
    let setting = app.db.system_setting().await.map_err(to_server_error)?;

    let Some(smtp) = setting.smtp.clone() else {
        return Ok(ProbeResult {
            ok: false,
            detail: "先に SMTP の設定を保存してください".into(),
        });
    };
    let Some(from) = setting.smtp_from_address.clone() else {
        return Ok(ProbeResult {
            ok: false,
            detail: "先に差出人アドレスを保存してください".into(),
        });
    };
    let Some(user) = app
        .db
        .find_user(&session.user)
        .await
        .map_err(to_server_error)?
    else {
        return Err(forbidden());
    };

    let password = app
        .cipher
        .open(&smtp.password_enc)
        .map_err(to_server_error)?;
    let outcome =
        crate::settings_service::send_test_mail(&smtp, &password, &from, &user.email).await;
    Ok(match outcome {
        Ok(()) => ProbeResult {
            ok: true,
            detail: format!("接続に成功しました（{} 宛に送信しました）", user.email),
        },
        Err(reason) => ProbeResult {
            ok: false,
            detail: reason,
        },
    })
}

/// Try to reach the SSO issuer (E-14-05).
#[server(TestSsoSettings, "/api")]
pub async fn test_sso_settings(issuer_url: String) -> Result<ProbeResult, ServerFnError> {
    use crate::server_fns::guard::{forbidden, require_context, state};
    use crate::server_fns::support::to_server_error;
    use cobalt_core::authz::can_administer_system;

    let context = require_context().await?;
    if !can_administer_system(&context) {
        return Err(forbidden());
    }
    // 保存前に試せることが C-14-08 の眼目なので、入力された値を使う。
    // 空欄のときだけ保存済みのものに落とす。
    let issuer = if issuer_url.trim().is_empty() {
        state()
            .db
            .system_setting()
            .await
            .map_err(to_server_error)?
            .sso_issuer_url
            .unwrap_or_default()
    } else {
        issuer_url.trim().to_string()
    };

    Ok(match crate::settings_service::probe_issuer(&issuer).await {
        Ok(()) => ProbeResult {
            ok: true,
            detail: "接続に成功しました".into(),
        },
        Err(reason) => ProbeResult {
            ok: false,
            detail: reason,
        },
    })
}

/// Try to reach the media server (E-14-13).
#[server(TestMediaServer, "/api")]
pub async fn test_media_server(url: String) -> Result<ProbeResult, ServerFnError> {
    use crate::server_fns::guard::{forbidden, require_context, state};
    use crate::server_fns::support::to_server_error;
    use cobalt_core::authz::can_administer_system;

    let context = require_context().await?;
    if !can_administer_system(&context) {
        return Err(forbidden());
    }
    let target = if url.trim().is_empty() {
        state()
            .db
            .system_setting()
            .await
            .map_err(to_server_error)?
            .media_server_url
            .unwrap_or_default()
    } else {
        url.trim().to_string()
    };

    Ok(match crate::settings_service::probe_url(&target).await {
        Ok(()) => ProbeResult {
            ok: true,
            detail: "接続に成功しました".into(),
        },
        Err(reason) => ProbeResult {
            ok: false,
            detail: reason,
        },
    })
}

// --- 内側の道具 ------------------------------------------------------------

/// Record that the settings changed (E-14-15, `09_runtime_spec.md` §10).
///
/// What changed is named by view, never by value: the settings hold secrets,
/// and `design/05_non_functional.md` §8 keeps those out of the audit log.
#[cfg(feature = "ssr")]
async fn audit(
    db: &cobalt_db::Db,
    actor: &cobalt_core::ids::UserId,
    label: &str,
    action: &str,
    view: &str,
) {
    use cobalt_core::models::system::{AuditCategory, AuditResult};
    use cobalt_db::NewAuditEntry;

    let _ = db
        .append_audit(NewAuditEntry {
            actor: Some(actor.clone()),
            actor_label: label.to_string(),
            category: AuditCategory::SystemSetting,
            action: action.to_string(),
            target_kind: Some("system_setting".to_string()),
            target: Some(view.to_string()),
            target_label: Some(view_label(view).to_string()),
            result: AuditResult::Success,
            detail: None,
            remote_addr: None,
        })
        .await;
}

/// The Japanese name of a view, for the audit log.
#[cfg(feature = "ssr")]
fn view_label(view: &str) -> &'static str {
    match view {
        "storage" => "ストレージ",
        "auth" => "認証・SSO",
        "notification" => "通知・メール送信",
        "meeting" => "Web会議",
        _ => "システム設定",
    }
}

/// Describe the storage root for the state line (C-14-03).
#[cfg(feature = "ssr")]
async fn describe_storage(
    app: &crate::state::AppState,
    setting: &cobalt_core::models::system::SystemSetting,
) -> crate::server_fns::views::StorageState {
    use cobalt_storage::RootStatus;

    let status = app.storage_status.read().await.clone();
    let (word, reason) = match &status {
        RootStatus::NotConfigured => ("not_configured", String::new()),
        RootStatus::Ready => ("ready", String::new()),
        RootStatus::Unavailable { reason } => ("unavailable", reason.clone()),
    };

    // 空き容量は、設定されている道から読む。まだ無ければ読まない。
    let capacity = setting
        .storage_root_path
        .as_deref()
        .filter(|path| !path.trim().is_empty())
        .and_then(|path| cobalt_storage::StorageRoot::new(path).capacity());

    crate::server_fns::views::StorageState {
        status: word.to_string(),
        reason,
        available_bytes: capacity.map(|room| room.available_bytes),
        total_bytes: capacity.map(|room| room.total_bytes),
        running_low: capacity.is_some_and(|room| room.used_fraction() >= CAPACITY_WARN_AT),
    }
}

/// Where the SSO provider sends the browser back (C-14-07).
#[cfg(feature = "ssr")]
fn redirect_uri() -> String {
    // 公開URLを設定として持たせるところまでは仕様が求めていないので、
    // 経路だけを示す。SSO 側にはこの末尾を自分の基底URLに足してもらう。
    "/api/sso/callback".to_string()
}

/// `None` for an empty string, so an unset field stays absent in storage.
#[cfg(feature = "ssr")]
fn non_empty(value: &str) -> Option<String> {
    (!value.trim().is_empty()).then(|| value.trim().to_string())
}

/// The wire word for a match key.
#[cfg(feature = "ssr")]
fn match_key_word(key: cobalt_core::models::system::SsoMatchKey) -> String {
    use cobalt_core::models::system::SsoMatchKey;
    match key {
        SsoMatchKey::Email => "email",
        SsoMatchKey::UserId => "user_id",
        SsoMatchKey::ExternalId => "external_id",
    }
    .to_string()
}

/// Read a match key back, `None` when nothing was chosen.
#[cfg(feature = "ssr")]
fn parse_match_key(raw: &str) -> Option<cobalt_core::models::system::SsoMatchKey> {
    use cobalt_core::models::system::SsoMatchKey;
    match raw {
        "email" => Some(SsoMatchKey::Email),
        "user_id" => Some(SsoMatchKey::UserId),
        "external_id" => Some(SsoMatchKey::ExternalId),
        _ => None,
    }
}

/// The wire word for transport security.
#[cfg(feature = "ssr")]
fn encryption_word(encryption: cobalt_core::models::common::MailEncryption) -> String {
    use cobalt_core::models::common::MailEncryption;
    match encryption {
        MailEncryption::None => "none",
        MailEncryption::SslTls => "ssl_tls",
        MailEncryption::Starttls => "starttls",
    }
    .to_string()
}

/// Read transport security back. Anything unrecognised becomes STARTTLS —
/// the safer of the two the screen offers.
#[cfg(feature = "ssr")]
fn parse_encryption(raw: &str) -> cobalt_core::models::common::MailEncryption {
    use cobalt_core::models::common::MailEncryption;
    match raw {
        "none" => MailEncryption::None,
        "ssl_tls" => MailEncryption::SslTls,
        _ => MailEncryption::Starttls,
    }
}

/// Save the relay settings (E-14-27, E-14-28).
///
/// The relay is optional. Saved empty, meetings still work — only the people
/// whose network needs a relay are shut out, which is a different failure from
/// having no media server at all (`design/09_runtime_spec.md` §6.6). The
/// screen says so before storing it.
#[server(SaveTurnSettings, "/api")]
pub async fn save_turn_settings(
    endpoints: String,
    turn_secret: String,
    credential_ttl_hours: u32,
) -> Result<(), ServerFnError> {
    use crate::server_fns::guard::{forbidden, require_context, require_session, state};
    use crate::server_fns::support::{actor_label, to_domain_error, to_server_error};
    use cobalt_core::authz::can_administer_system;
    use cobalt_core::models::system::TurnEndpoint;
    use cobalt_core::settings::{validate_credential_ttl, validate_turn_endpoint};

    let session = require_session().await?;
    let context = require_context().await?;
    if !can_administer_system(&context) {
        return Err(forbidden());
    }
    validate_credential_ttl(credential_ttl_hours).map_err(to_domain_error)?;

    // 画面からは改行区切りで届く。空行は落とす。
    let mut wanted = Vec::new();
    for line in endpoints.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        validate_turn_endpoint(line).map_err(to_domain_error)?;
        if !wanted.iter().any(|kept: &TurnEndpoint| kept.url == line) {
            wanted.push(TurnEndpoint {
                url: line.to_string(),
            });
        }
    }

    let app = state();
    let sealed = (!turn_secret.trim().is_empty())
        .then(|| app.cipher.seal(turn_secret.trim()))
        .transpose()
        .map_err(to_server_error)?;

    let actor = cobalt_core::models::common::ActorRef::User(session.user.clone());
    app.db
        .update_system_setting(actor, |setting| {
            setting.turn_endpoints = wanted;
            // 入力が空なら、保存済みの秘密をそのまま残す（再入力でのみ更新）。
            if let Some(sealed) = sealed {
                setting.turn_secret_enc = Some(sealed);
            }
            setting.media_credential_ttl_hours = Some(credential_ttl_hours);
        })
        .await
        .map_err(to_server_error)?;

    let label = actor_label(&app.db, &session.user).await?;
    audit(&app.db, &session.user, &label, "update", "turn").await;
    Ok(())
}

/// Replace the instance's push key pair (S-14-3).
///
/// Every registered browser is forgotten with it: their subscriptions were
/// made against the old key and the push services would refuse the new one.
#[server(RegeneratePushKeys, "/api")]
pub async fn regenerate_push_keys() -> Result<String, ServerFnError> {
    use crate::server_fns::guard::{forbidden, require_context, require_session, state};
    use crate::server_fns::support::actor_label;
    use cobalt_core::authz::can_administer_system;

    let session = require_session().await?;
    let context = require_context().await?;
    if !can_administer_system(&context) {
        return Err(forbidden());
    }
    let app = state();
    let actor = cobalt_core::models::common::ActorRef::User(session.user.clone());
    let public = crate::push_service::regenerate(&app.db, &app.cipher, actor)
        .await
        .map_err(ServerFnError::new)?;
    let label = actor_label(&app.db, &session.user).await?;
    audit(
        &app.db,
        &session.user,
        &label,
        "regenerate_push_keys",
        "notification",
    )
    .await;
    Ok(public)
}
