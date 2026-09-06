//! Handing a participant what they need to reach the media server
//! (`design/09_runtime_spec.md` §6.3, §6.4).
//!
//! The shapes of the credentials live in `cobalt_core::media`, where they can
//! be pinned down by tests. What is here is the part that needs the system
//! settings: which server, which secret, for how long — and the refusal when
//! any of that is missing.
//!
//! Nothing here decides *whether* someone may join. That is settled before
//! this runs (`design/09_runtime_spec.md` §6.4 の表), so that a change to the
//! wording of a credential can never quietly widen who receives one.

use cobalt_core::media::{join_token, relay_credential, JoinRequest, RoomPermissions};
use cobalt_core::models::system::SystemSetting;
use cobalt_core::settings::DEFAULT_CREDENTIAL_TTL_HOURS;
use cobalt_db::SecretCipher;

use crate::server_fns::views::{IceServerView, JoinGrantView};

/// Why a participant cannot be sent to the media server.
///
/// Told apart because they mean different things to whoever is watching: one
/// is a system that was never finished, the other a key that cannot be read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GrantRefused {
    /// S-14-4 was never filled in. Meetings are off entirely (§6.6).
    NotConfigured,
    /// The secret is stored but will not open — usually a changed encryption
    /// key (`design/05_non_functional.md` §6.1).
    SecretUnreadable,
}

impl GrantRefused {
    /// The wording for the screen.
    #[must_use]
    pub const fn message(&self) -> &'static str {
        match self {
            // **何をすればよいかまで言う。** 「利用できません」だけでは、
            // 壊れているのか設定していないのかが読み手に分からない
            //（実機確認 2026-09-03）。
            Self::NotConfigured => {
                "Web会議を利用できません。システム設定でメディアサーバを登録してください"
            }
            Self::SecretUnreadable => "メディアサーバの設定を読み取れません",
        }
    }
}

/// How long an issued credential lives, in seconds.
#[must_use]
pub fn ttl_seconds(setting: &SystemSetting) -> i64 {
    i64::from(
        setting
            .media_credential_ttl_hours
            .unwrap_or(DEFAULT_CREDENTIAL_TTL_HOURS),
    ) * 3600
}

/// Build everything one participant needs for one meeting.
///
/// The relay is deliberately optional: without it the meeting still works for
/// everyone who reaches the server directly (§6.6). A missing media server is
/// not optional, and refuses.
///
/// # Errors
/// [`GrantRefused`] when the media server is unset, or its secret will not open.
pub fn grant(
    setting: &SystemSetting,
    cipher: &SecretCipher,
    user: &str,
    display_name: &str,
    room: &str,
    now: i64,
) -> Result<JoinGrantView, GrantRefused> {
    let url = setting
        .media_server_url
        .as_deref()
        .map(str::trim)
        .filter(|url| !url.is_empty())
        .ok_or(GrantRefused::NotConfigured)?;
    let api_key = setting
        .media_server_api_key
        .as_deref()
        .map(str::trim)
        .filter(|key| !key.is_empty())
        .ok_or(GrantRefused::NotConfigured)?;
    let sealed = setting
        .media_server_secret_enc
        .as_ref()
        .ok_or(GrantRefused::NotConfigured)?;
    let secret = cipher
        .open(sealed)
        .map_err(|_| GrantRefused::SecretUnreadable)?;

    let ttl = ttl_seconds(setting);
    let token = join_token(
        &JoinRequest {
            // 署名した鍵を示す識別子。秘密ではない。
            api_key,
            room,
            user,
            display_name,
            permissions: RoomPermissions::participant(),
            now,
            ttl_seconds: ttl,
        },
        &secret,
    );

    Ok(JoinGrantView {
        media_server_url: url.to_string(),
        room: room.to_string(),
        token,
        ice_servers: ice_servers(setting, cipher, user, now, ttl),
    })
}

/// The relays this participant should try, with credentials that expire.
///
/// An empty list is a valid answer, and the common one: most people reach the
/// server directly and never touch a relay (§6.4).
fn ice_servers(
    setting: &SystemSetting,
    cipher: &SecretCipher,
    user: &str,
    now: i64,
    ttl: i64,
) -> Vec<IceServerView> {
    if setting.turn_endpoints.is_empty() {
        return Vec::new();
    }
    // 秘密が読めなければ中継は使えないが、会議そのものは成立する。
    let Some(secret) = setting
        .turn_secret_enc
        .as_ref()
        .and_then(|sealed| cipher.open(sealed).ok())
    else {
        return Vec::new();
    };
    let credential = relay_credential(user, now, ttl, &secret);
    // 1つの資格情報を全接続先で使う。同じ中継の別の入口だからである。
    vec![IceServerView {
        urls: setting
            .turn_endpoints
            .iter()
            .map(|endpoint| endpoint.url.clone())
            .collect(),
        username: credential.username,
        credential: credential.password,
    }]
}

#[cfg(test)]
mod tests {
    use super::*;
    use cobalt_core::models::common::{ActorRef, Meta};
    use cobalt_core::models::system::TurnEndpoint;

    fn cipher() -> SecretCipher {
        SecretCipher::new("test-key-for-the-meeting-service")
    }

    fn settings(cipher: &SecretCipher) -> SystemSetting {
        let mut setting =
            SystemSetting::defaults(Meta::created(ActorRef::System, chrono::Utc::now()));
        setting.media_server_url = Some("wss://media.example.jp".to_string());
        setting.media_server_api_key = Some("cobalt".to_string());
        setting.media_server_secret_enc = Some(cipher.seal("the-shared-secret").expect("seal"));
        setting
    }

    #[test]
    fn without_a_media_server_nobody_is_sent_anywhere() {
        let cipher = cipher();
        let bare = SystemSetting::defaults(Meta::created(ActorRef::System, chrono::Utc::now()));
        assert_eq!(
            grant(&bare, &cipher, "USER-A", "太郎", "MEET-A", 1_000),
            Err(GrantRefused::NotConfigured)
        );
    }

    #[test]
    fn a_secret_without_a_key_is_still_unconfigured() {
        // どちらが欠けても、メディアサーバはトークンを受け取れない。
        let cipher = cipher();
        let mut setting = settings(&cipher);
        setting.media_server_api_key = None;
        assert_eq!(
            grant(&setting, &cipher, "USER-A", "太郎", "MEET-A", 1_000),
            Err(GrantRefused::NotConfigured)
        );
    }

    #[test]
    fn a_url_without_a_secret_is_still_unconfigured() {
        let cipher = cipher();
        let mut setting = settings(&cipher);
        setting.media_server_secret_enc = None;
        assert_eq!(
            grant(&setting, &cipher, "USER-A", "太郎", "MEET-A", 1_000),
            Err(GrantRefused::NotConfigured)
        );
    }

    #[test]
    fn a_grant_names_the_meeting_and_the_person() {
        let cipher = cipher();
        let granted = grant(
            &settings(&cipher),
            &cipher,
            "USER-A",
            "太郎",
            "MEET-A",
            1_000,
        )
        .expect("設定は揃っている");
        assert_eq!(granted.media_server_url, "wss://media.example.jp");
        assert_eq!(granted.room, "MEET-A");
        assert!(!granted.token.is_empty());
    }

    #[test]
    fn the_configured_key_reaches_the_token() {
        // 鍵の名前が主張に入らないと、メディアサーバは秘密を引けず全部拒む。
        // 名前を変えればトークンが変わることが、届いていることの証拠になる。
        let cipher = cipher();
        let one = grant(
            &settings(&cipher),
            &cipher,
            "USER-A",
            "太郎",
            "MEET-A",
            1_000,
        )
        .expect("設定は揃っている");
        let mut renamed = settings(&cipher);
        renamed.media_server_api_key = Some("別の鍵".to_string());
        let other =
            grant(&renamed, &cipher, "USER-A", "太郎", "MEET-A", 1_000).expect("設定は揃っている");
        assert_ne!(one.token, other.token);
    }

    #[test]
    fn a_meeting_without_a_relay_still_grants() {
        let cipher = cipher();
        let granted = grant(
            &settings(&cipher),
            &cipher,
            "USER-A",
            "太郎",
            "MEET-A",
            1_000,
        )
        .expect("設定は揃っている");
        // 中継が無いことは失敗ではない。直接つながる人には関係がない（§6.6）。
        assert!(granted.ice_servers.is_empty());
    }

    #[test]
    fn a_relay_is_offered_with_a_credential_that_expires() {
        let cipher = cipher();
        let mut setting = settings(&cipher);
        setting.turn_endpoints = vec![
            TurnEndpoint {
                url: "turn:turn.example.jp:3478?transport=udp".to_string(),
            },
            TurnEndpoint {
                url: "turns:turn.example.jp:443?transport=tcp".to_string(),
            },
        ];
        setting.turn_secret_enc = Some(cipher.seal("relay-secret").expect("seal"));

        let granted =
            grant(&setting, &cipher, "USER-A", "太郎", "MEET-A", 1_000).expect("設定は揃っている");
        let relay = granted.ice_servers.first().expect("中継が1件");
        // 同じ中継の入口が2つ。資格情報は共通で足りる。
        assert_eq!(relay.urls.len(), 2);
        assert_eq!(relay.username, format!("{}:USER-A", 1_000 + 4 * 3600));
        assert!(!relay.credential.is_empty());
    }

    #[test]
    fn a_relay_without_its_secret_is_left_out_rather_than_failing() {
        let cipher = cipher();
        let mut setting = settings(&cipher);
        setting.turn_endpoints = vec![TurnEndpoint {
            url: "turn:turn.example.jp:3478".to_string(),
        }];
        // 秘密を入れないまま接続先だけがある状態。
        let granted =
            grant(&setting, &cipher, "USER-A", "太郎", "MEET-A", 1_000).expect("会議はできる");
        assert!(granted.ice_servers.is_empty());
    }

    #[test]
    fn the_life_of_a_credential_follows_the_setting() {
        let cipher = cipher();
        let mut setting = settings(&cipher);
        assert_eq!(ttl_seconds(&setting), 4 * 3600);
        setting.media_credential_ttl_hours = Some(12);
        assert_eq!(ttl_seconds(&setting), 12 * 3600);
    }
}
