//! Checking the system settings (`design/screen_settings.md` §5).
//!
//! The settings are one record but five screens, and each screen saves only
//! its own part. So the checks are grouped the same way: a save of the storage
//! view is judged on the storage fields alone, and cannot be blocked by an SSO
//! setting somebody else left half-finished.
//!
//! Paths are checked for shape here and for reachability by the server — this
//! crate has no business touching a file system, and the screen needs the
//! shape check before anything is sent.

use crate::error::{CoreError, CoreResult};
use crate::messages;
use crate::models::system::{SsoMatchKey, SystemSetting};

/// What the storage view (S-14-1) may set.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StorageSettings {
    pub storage_root_path: String,
    pub max_file_size_gb: u32,
    pub default_org_quota_gb: u32,
}

/// What the authentication view (S-14-2) may set.
///
/// The client secret is absent when it is being left alone: a saved secret is
/// never read back to the screen, so an empty box means 「変えない」 rather
/// than 「消す」 (`design/screen_settings.md` §7).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuthSettings {
    pub sso_enabled: bool,
    pub sso_issuer_url: String,
    pub sso_client_id: String,
    pub sso_client_secret: Option<String>,
    pub sso_match_key: Option<SsoMatchKey>,
    pub password_min_length: usize,
    pub session_hours: u32,
    pub session_persistent_days: u32,
    pub login_attempt_limit: u32,
}

/// What the notification view (S-14-3) may set.
///
/// Held as the screen sends it rather than as a [`MailServerConfig`]: the
/// password is encrypted by the server, so the shape that travels has no
/// place to put one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NotificationSettings {
    /// False when mail sending is being turned off entirely.
    pub smtp_enabled: bool,
    pub smtp_host: String,
    pub smtp_port: u16,
    pub smtp_from_address: String,
}

/// Check a save of the storage view.
///
/// # Errors
/// [`CoreError::Validation`] naming the offending field.
pub fn validate_storage(settings: &StorageSettings) -> CoreResult<()> {
    validate_absolute_path("storage_root_path", &settings.storage_root_path)?;
    if !(1..=100).contains(&settings.max_file_size_gb) {
        return Err(CoreError::validation(
            "max_file_size_gb",
            messages::RANGE_1_TO_100,
        ));
    }
    // 0 は無制限。上限そのものが無いので、上側の検査もしない。
    Ok(())
}

/// Check a save of the authentication view.
///
/// The SSO fields are only judged when SSO is being switched on: half-filled
/// settings are allowed to sit there while it is off (E-14-04 refuses the
/// switch, not the storing).
///
/// # Errors
/// [`CoreError::Validation`] naming the offending field.
pub fn validate_auth(settings: &AuthSettings, secret_already_stored: bool) -> CoreResult<()> {
    if settings.sso_enabled {
        let issuer = settings.sso_issuer_url.trim();
        if !issuer_scheme_allowed(issuer) {
            return Err(CoreError::validation(
                "sso_issuer_url",
                messages::SSO_ISSUER_SCHEME,
            ));
        }
        if settings.sso_client_id.trim().is_empty() {
            return Err(CoreError::validation(
                "sso_client_id",
                messages::SSO_CLIENT_ID_REQUIRED,
            ));
        }
        // 空欄は「変えない」の意味なので、既に入っていれば足りている。
        let secret_given = settings
            .sso_client_secret
            .as_deref()
            .is_some_and(|value| !value.trim().is_empty());
        if !secret_given && !secret_already_stored {
            return Err(CoreError::validation(
                "sso_client_secret",
                messages::SSO_CLIENT_SECRET_REQUIRED,
            ));
        }
        if settings.sso_match_key.is_none() {
            return Err(CoreError::validation(
                "sso_match_key",
                messages::SSO_MATCH_KEY_REQUIRED,
            ));
        }
    }

    if !(8..=128).contains(&settings.password_min_length) {
        return Err(CoreError::validation(
            "password_min_length",
            messages::RANGE_8_TO_128,
        ));
    }
    if !(1..=24).contains(&settings.session_hours) {
        return Err(CoreError::validation(
            "session_hours",
            messages::RANGE_1_TO_24,
        ));
    }
    if !(1..=90).contains(&settings.session_persistent_days) {
        return Err(CoreError::validation(
            "session_persistent_days",
            messages::RANGE_1_TO_90,
        ));
    }
    if !(3..=20).contains(&settings.login_attempt_limit) {
        return Err(CoreError::validation(
            "login_attempt_limit",
            messages::RANGE_3_TO_20,
        ));
    }
    Ok(())
}

/// Check a save of the notification view.
///
/// # Errors
/// [`CoreError::Validation`] naming the offending field.
pub fn validate_notification(settings: &NotificationSettings) -> CoreResult<()> {
    if !settings.smtp_enabled {
        // 送信そのものを置かないなら、差出人も要らない。
        return Ok(());
    }
    validate_host("smtp_host", &settings.smtp_host)?;
    if settings.smtp_port == 0 {
        return Err(CoreError::validation("smtp_port", messages::PORT_RANGE));
    }
    crate::validation::validate_email("smtp_from_address", &settings.smtp_from_address)?;
    Ok(())
}

/// Check where backups are to be written (§5, F-16 が使う).
///
/// The one rule worth having here is the last: a backup under the storage root
/// is lost together with what it was protecting.
///
/// # Errors
/// [`CoreError::Validation`] when the path is not absolute, or sits under the
/// storage root.
pub fn validate_backup_path(path: &str, storage_root: Option<&str>) -> CoreResult<()> {
    validate_absolute_path("backup_path", path)?;
    if let Some(root) = storage_root {
        if is_inside(path, root) {
            return Err(CoreError::validation(
                "backup_path",
                messages::BACKUP_INSIDE_STORAGE,
            ));
        }
    }
    Ok(())
}

/// Whether `path` is the same as `root` or sits beneath it.
///
/// Compared segment by segment so that `/var/lib/cobalt-backups` is not taken
/// for a child of `/var/lib/cobalt`.
fn is_inside(path: &str, root: &str) -> bool {
    let segments = |value: &str| {
        value
            .replace('\\', "/")
            .split('/')
            .filter(|part| !part.is_empty() && *part != ".")
            .map(str::to_ascii_lowercase)
            .collect::<Vec<_>>()
    };
    let (path, root) = (segments(path), segments(root));
    root.is_empty() || path.len() >= root.len() && path[..root.len()] == root[..]
}

/// A path must be absolute, so that what it means does not depend on where the
/// server happens to have been started.
fn validate_absolute_path(field: &str, value: &str) -> CoreResult<()> {
    let path = value.trim();
    // Unix の `/…` と Windows の `C:\…`・UNC の `\\…` を受ける。
    let absolute = path.starts_with('/')
        || path.starts_with("\\\\")
        || path
            .as_bytes()
            .get(1..3)
            .is_some_and(|tail| tail == b":\\" || tail == b":/");
    if path.is_empty() || !absolute {
        return Err(CoreError::validation(field, messages::PATH_NOT_WRITABLE));
    }
    Ok(())
}

/// A host name or address: no spaces, no scheme, no path.
fn validate_host(field: &str, value: &str) -> CoreResult<()> {
    let host = value.trim();
    let shaped = !host.is_empty()
        && !host.contains(char::is_whitespace)
        && !host.contains("://")
        && !host.contains('/')
        && host
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | ':' | '[' | ']' | '_'));
    if !shaped {
        return Err(CoreError::validation(field, messages::HOST_NAME_INVALID));
    }
    Ok(())
}

/// Which external dependencies are configured, for the state display (§3) and
/// the startup report (`design/09_runtime_spec.md` §1.1 step 6).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Configured {
    pub storage: bool,
    pub sso: bool,
    pub smtp: bool,
    pub push: bool,
    pub media_server: bool,
}

impl Configured {
    /// Read off a settings record what has been filled in.
    pub fn of(setting: &SystemSetting) -> Self {
        Self {
            storage: setting
                .storage_root_path
                .as_deref()
                .is_some_and(|path| !path.trim().is_empty()),
            sso: setting.sso_enabled,
            smtp: setting.smtp.is_some(),
            push: setting.push_keys_enc.is_some(),
            media_server: setting
                .media_server_url
                .as_deref()
                .is_some_and(|url| !url.trim().is_empty()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn storage() -> StorageSettings {
        StorageSettings {
            storage_root_path: "/var/lib/cobalt/storage".into(),
            max_file_size_gb: 2,
            default_org_quota_gb: 500,
        }
    }

    fn auth() -> AuthSettings {
        AuthSettings {
            sso_enabled: false,
            sso_issuer_url: String::new(),
            sso_client_id: String::new(),
            sso_client_secret: None,
            sso_match_key: None,
            password_min_length: 12,
            session_hours: 8,
            session_persistent_days: 30,
            login_attempt_limit: 5,
        }
    }

    #[test]
    fn the_defaults_pass() {
        assert!(validate_storage(&storage()).is_ok());
        assert!(validate_auth(&auth(), false).is_ok());
    }

    #[test]
    fn a_relative_root_is_refused() {
        let mut settings = storage();
        settings.storage_root_path = "storage".into();
        let refusal = validate_storage(&settings).unwrap_err().to_string();
        assert!(refusal.contains("書き込めません"), "{refusal}");
    }

    #[test]
    fn a_windows_root_is_absolute_too() {
        let mut settings = storage();
        settings.storage_root_path = r"D:\cobalt\storage".into();
        assert!(validate_storage(&settings).is_ok());
    }

    #[test]
    fn the_file_size_limit_has_a_range() {
        let mut settings = storage();
        settings.max_file_size_gb = 0;
        assert!(validate_storage(&settings).is_err());
        settings.max_file_size_gb = 101;
        assert!(validate_storage(&settings).is_err());
        settings.max_file_size_gb = 100;
        assert!(validate_storage(&settings).is_ok());
    }

    #[test]
    fn no_quota_means_unlimited_rather_than_invalid() {
        let mut settings = storage();
        settings.default_org_quota_gb = 0;
        assert!(validate_storage(&settings).is_ok(), "0は無制限");
    }

    #[test]
    fn half_filled_sso_is_kept_while_it_is_off() {
        let mut settings = auth();
        settings.sso_issuer_url = "http://sso.example.jp".into();
        assert!(validate_auth(&settings, false).is_ok(), "切っていれば通る");
    }

    #[test]
    fn turning_sso_on_demands_every_field() {
        let mut settings = auth();
        settings.sso_enabled = true;
        settings.sso_issuer_url = "http://sso.example.jp".into();
        assert!(
            validate_auth(&settings, false)
                .unwrap_err()
                .to_string()
                .contains("https"),
            "平文の発行者URLは拒む"
        );

        settings.sso_issuer_url = "https://sso.example.jp".into();
        assert!(validate_auth(&settings, false).is_err(), "クライアントID");
        settings.sso_client_id = "cobalt".into();
        assert!(validate_auth(&settings, false).is_err(), "秘密");
        settings.sso_client_secret = Some("s3cret".into());
        assert!(validate_auth(&settings, false).is_err(), "突合キー");
        settings.sso_match_key = Some(SsoMatchKey::Email);
        assert!(validate_auth(&settings, false).is_ok());
    }

    #[test]
    fn a_stored_secret_need_not_be_typed_again() {
        let mut settings = auth();
        settings.sso_enabled = true;
        settings.sso_issuer_url = "https://sso.example.jp".into();
        settings.sso_client_id = "cobalt".into();
        settings.sso_match_key = Some(SsoMatchKey::Email);
        settings.sso_client_secret = None;
        assert!(validate_auth(&settings, true).is_ok(), "保存済みなら足りる");
        assert!(validate_auth(&settings, false).is_err(), "無ければ足りない");
    }

    /// One numeric field of the authentication view: what to call it, how to
    /// set it, and the ends of the range §5 gives it.
    type Bounded = (&'static str, fn(&mut AuthSettings, u32), u32, u32);

    #[test]
    fn the_numeric_limits_match_the_specification() {
        let cases: [Bounded; 4] = [
            (
                "パスワード最小文字数",
                |s, v| s.password_min_length = v as usize,
                8,
                128,
            ),
            ("セッション（通常）", |s, v| s.session_hours = v, 1, 24),
            (
                "セッション（保持時）",
                |s, v| s.session_persistent_days = v,
                1,
                90,
            ),
            (
                "ログイン試行の上限",
                |s, v| s.login_attempt_limit = v,
                3,
                20,
            ),
        ];
        for (label, set, low, high) in cases {
            let mut settings = auth();
            set(&mut settings, low - 1);
            assert!(
                validate_auth(&settings, false).is_err(),
                "{label}: 下限の1つ下"
            );
            set(&mut settings, low);
            assert!(
                validate_auth(&settings, false).is_ok(),
                "{label}: 下限ちょうど"
            );
            set(&mut settings, high);
            assert!(
                validate_auth(&settings, false).is_ok(),
                "{label}: 上限ちょうど"
            );
            set(&mut settings, high + 1);
            assert!(
                validate_auth(&settings, false).is_err(),
                "{label}: 上限の1つ上"
            );
        }
    }

    #[test]
    fn a_backup_under_the_storage_root_is_refused() {
        let root = Some("/var/lib/cobalt/storage");
        let refusal = validate_backup_path("/var/lib/cobalt/storage/backups", root)
            .unwrap_err()
            .to_string();
        assert!(refusal.contains("ストレージ root の配下"), "{refusal}");
        assert!(validate_backup_path("/var/backups/cobalt", root).is_ok());
    }

    #[test]
    fn a_sibling_of_the_root_is_not_inside_it() {
        // 文字列の前方一致で見ると、これを配下と誤る。
        let root = Some("/var/lib/cobalt");
        assert!(validate_backup_path("/var/lib/cobalt-backups", root).is_ok());
    }

    #[test]
    fn the_root_itself_counts_as_inside() {
        let root = Some("/var/lib/cobalt/storage");
        assert!(validate_backup_path("/var/lib/cobalt/storage", root).is_err());
    }

    fn notification(host: &str) -> NotificationSettings {
        NotificationSettings {
            smtp_enabled: true,
            smtp_host: host.into(),
            smtp_port: 587,
            smtp_from_address: "no-reply@cobalt.test".into(),
        }
    }

    #[test]
    fn a_host_name_carries_no_scheme_or_path() {
        assert!(validate_notification(&notification("smtp.example.jp")).is_ok());
        assert!(validate_notification(&notification("smtps://smtp.example.jp")).is_err());
        assert!(validate_notification(&notification("smtp.example.jp/send")).is_err());
        assert!(validate_notification(&notification("smtp example jp")).is_err());
        assert!(validate_notification(&notification("192.0.2.25")).is_ok());
    }

    #[test]
    fn the_sender_must_be_an_address() {
        let mut settings = notification("smtp.example.jp");
        settings.smtp_from_address = "cobalt".into();
        assert!(validate_notification(&settings).is_err());
    }

    #[test]
    fn no_smtp_at_all_is_allowed() {
        let mut settings = notification("");
        settings.smtp_enabled = false;
        settings.smtp_from_address = String::new();
        assert!(validate_notification(&settings).is_ok(), "使わない選択");
    }
}

/// The default life of a join token and a relay credential
/// (`design/09_runtime_spec.md` §6.3): a long meeting plus room to reconnect.
pub const DEFAULT_CREDENTIAL_TTL_HOURS: u32 = 4;

/// Check one relay address (E-14-28).
///
/// Only the scheme is judged. Hosts and ports are the operator's business, and
/// a relay is often reached by an address this code cannot resolve.
///
/// # Errors
/// Returns an error when the scheme is not `turn:` or `turns:`.
pub fn validate_turn_endpoint(url: &str) -> CoreResult<()> {
    let url = url.trim();
    if url.is_empty() {
        return Err(CoreError::validation(
            "turn_endpoint",
            "中継サーバの接続先を入力してください",
        ));
    }
    if !(url.starts_with("turn:") || url.starts_with("turns:")) {
        return Err(CoreError::validation(
            "turn_endpoint",
            "turn: または turns: で始まる接続先を入力してください",
        ));
    }
    // `turn:` だけでは接続先が無い。
    if url
        .split_once(':')
        .is_none_or(|(_, rest)| rest.trim().is_empty())
    {
        return Err(CoreError::validation(
            "turn_endpoint",
            "中継サーバの接続先を入力してください",
        ));
    }
    Ok(())
}

/// Check the life of issued credentials (S-14-4).
///
/// # Errors
/// Returns an error outside 1〜24 hours.
pub fn validate_credential_ttl(hours: u32) -> CoreResult<()> {
    if (1..=24).contains(&hours) {
        Ok(())
    } else {
        Err(CoreError::validation(
            "credential_ttl",
            "有効期間は1〜24時間で指定してください",
        ))
    }
}

#[cfg(test)]
mod turn_tests {
    use super::*;

    #[test]
    fn a_relay_address_needs_a_relay_scheme() {
        assert!(validate_turn_endpoint("turn:turn.example.jp:3478?transport=udp").is_ok());
        assert!(validate_turn_endpoint("turns:turn.example.jp:443?transport=tcp").is_ok());
        // https を貼り付けた場合がいちばん多い。
        assert!(validate_turn_endpoint("https://turn.example.jp").is_err());
        assert!(validate_turn_endpoint("stun:stun.example.jp:3478").is_err());
        assert!(validate_turn_endpoint("").is_err());
    }

    #[test]
    fn a_scheme_on_its_own_is_not_an_address() {
        assert!(validate_turn_endpoint("turn:").is_err());
        assert!(validate_turn_endpoint("turns:  ").is_err());
    }

    #[test]
    fn the_life_of_a_credential_is_bounded() {
        assert!(validate_credential_ttl(1).is_ok());
        assert!(validate_credential_ttl(DEFAULT_CREDENTIAL_TTL_HOURS).is_ok());
        assert!(validate_credential_ttl(24).is_ok());
        // 0 は「失効済み」を配ることになる。
        assert!(validate_credential_ttl(0).is_err());
        assert!(validate_credential_ttl(25).is_err());
    }
}

/// Whether an issuer URL may be used at all.
///
/// `https://` as the data model requires (`07_data_model.md` §9.4). The one
/// exception is a loopback address over plain http — a provider run on the
/// same machine for verification (`deploy/dev-sso/`). Loopback traffic
/// cannot be intercepted from outside the host, which is what the rule is
/// protecting against.
#[must_use]
pub fn issuer_scheme_allowed(issuer: &str) -> bool {
    if issuer.starts_with("https://") {
        return true;
    }
    let Some(rest) = issuer.strip_prefix("http://") else {
        return false;
    };
    let host = rest.split(['/', ':', '?']).next().unwrap_or_default();
    matches!(host, "127.0.0.1" | "localhost" | "[::1]")
}

#[cfg(test)]
mod issuer_scheme_tests {
    use super::issuer_scheme_allowed;

    #[test]
    fn only_https_or_loopback_passes() {
        assert!(issuer_scheme_allowed("https://sso.example.jp"));
        assert!(issuer_scheme_allowed("http://127.0.0.1:5556/dex"));
        assert!(issuer_scheme_allowed("http://localhost:5556/dex"));
        assert!(!issuer_scheme_allowed("http://sso.example.jp"));
        assert!(!issuer_scheme_allowed("http://127.0.0.1.example.jp"));
        assert!(!issuer_scheme_allowed(""));
    }
}
