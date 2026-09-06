//! Credentials for joining a meeting (`design/09_runtime_spec.md` §6.3, §6.4).
//!
//! Three things are made or checked here, and all three lean on the one shared
//! secret the media server was configured with:
//!
//! - the **join token**, which lets someone into a room,
//! - the **relay credential**, which lets their media through a TURN server,
//! - the **signature on notifications** the media server sends back.
//!
//! They live in the domain crate rather than beside the server functions
//! because the shape of each is fixed by the spec, and because a shape is much
//! easier to pin down with tests than with a running media server. The secret
//! itself never appears here — it arrives as an argument.
//!
//! Nothing in this module writes to a log. A credential in a log file is a
//! credential in the hands of whoever reads the log
//! (`design/05_non_functional.md` §8).

use base64::Engine as _;
use hmac::{Hmac, Mac};
use serde::Serialize;
use sha2::{Digest, Sha256};

/// What a participant may do once inside (`design/09_runtime_spec.md` §6.3).
///
/// The host and an ordinary participant differ here, and a guest who is still
/// waiting never gets a token at all — that decision is made by the caller,
/// before anything in this module runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RoomPermissions {
    /// May send camera, microphone and screen.
    pub publish: bool,
    /// May receive what others send. False makes no sense for a meeting, but
    /// the field is here so a viewer-only role stays possible.
    pub subscribe: bool,
    /// May use the data channel, which carries the whiteboard (§6.7).
    pub publish_data: bool,
}

impl RoomPermissions {
    /// What everyone in a meeting gets.
    #[must_use]
    pub const fn participant() -> Self {
        Self {
            publish: true,
            subscribe: true,
            publish_data: true,
        }
    }
}

/// The claims a join token carries.
#[derive(Serialize)]
struct Claims<'a> {
    iss: &'a str,
    sub: &'a str,
    iat: i64,
    nbf: i64,
    exp: i64,
    name: &'a str,
    video: Video<'a>,
}

#[derive(Serialize)]
struct Video<'a> {
    room: &'a str,
    #[serde(rename = "roomJoin")]
    room_join: bool,
    #[serde(rename = "canPublish")]
    can_publish: bool,
    #[serde(rename = "canSubscribe")]
    can_subscribe: bool,
    #[serde(rename = "canPublishData")]
    can_publish_data: bool,
}

/// Everything needed to mint one join token.
pub struct JoinRequest<'a> {
    /// Which key signed this; the media server looks the secret up by it.
    pub api_key: &'a str,
    /// The meeting, as the media server knows it.
    pub room: &'a str,
    /// The user. Comes back on every notification, which is how a
    /// notification is tied to a person (§6.2).
    pub user: &'a str,
    /// Shown to other participants.
    pub display_name: &'a str,
    pub permissions: RoomPermissions,
    /// Seconds since the epoch. Passed in rather than read from the clock so
    /// the result can be pinned down in a test.
    pub now: i64,
    pub ttl_seconds: i64,
}

/// Mint a join token (`design/09_runtime_spec.md` §6.3).
///
/// A JSON Web Token signed with HMAC-SHA256. The identity travels in `sub`,
/// which is what the media server reports back on every notification.
#[must_use]
pub fn join_token(request: &JoinRequest, secret: &str) -> String {
    // The header never varies, so it never needs building.
    const HEADER: &str = "eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9";

    let claims = Claims {
        iss: request.api_key,
        sub: request.user,
        iat: request.now,
        nbf: request.now,
        exp: request.now + request.ttl_seconds,
        name: request.display_name,
        video: Video {
            room: request.room,
            room_join: true,
            can_publish: request.permissions.publish,
            can_subscribe: request.permissions.subscribe,
            can_publish_data: request.permissions.publish_data,
        },
    };
    // Serialising a struct of plain fields cannot fail.
    let payload = serde_json::to_vec(&claims).unwrap_or_default();

    let signing_input = format!("{HEADER}.{}", url64(&payload));
    let signature = hmac_sha256(secret.as_bytes(), signing_input.as_bytes());
    format!("{signing_input}.{}", url64(&signature))
}

/// Mint a token for operating the recorder (`design/09_runtime_spec.md` §6.5).
///
/// Separate from a join token, and deliberately so: this one may start and
/// stop recording but cannot enter a room, while a participant's token is the
/// other way about. Nobody is ever handed this one — it never leaves the
/// server.
#[must_use]
pub fn recorder_token(api_key: &str, secret: &str, now: i64, ttl_seconds: i64) -> String {
    const HEADER: &str = "eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9";

    let claims = serde_json::json!({
        "iss": api_key,
        "sub": api_key,
        "iat": now,
        "nbf": now,
        "exp": now + ttl_seconds,
        "video": { "roomRecord": true },
    });
    let payload = serde_json::to_vec(&claims).unwrap_or_default();
    let signing_input = format!("{HEADER}.{}", url64(&payload));
    let signature = hmac_sha256(secret.as_bytes(), signing_input.as_bytes());
    format!("{signing_input}.{}", url64(&signature))
}

/// A username and password for a TURN server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RelayCredential {
    /// `<expiry>:<user>`. The relay reads the expiry straight out of it, so no
    /// account has to exist on that side.
    pub username: String,
    pub password: String,
}

/// Mint a relay credential (`design/09_runtime_spec.md` §6.4).
///
/// The user id goes into the username on purpose: it lets the relay apply
/// per-user limits later without cobalt changing at all.
#[must_use]
pub fn relay_credential(user: &str, now: i64, ttl_seconds: i64, secret: &str) -> RelayCredential {
    let username = format!("{}:{user}", now + ttl_seconds);
    let digest = hmac_sha1(secret.as_bytes(), username.as_bytes());
    RelayCredential {
        username,
        password: base64::engine::general_purpose::STANDARD.encode(digest),
    }
}

/// Why a notification from the media server was not believed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NotificationRejected {
    /// Not a signature at all, or not one this code can read.
    Malformed,
    /// Signed with something other than the configured secret.
    BadSignature,
    /// The signature is genuine but describes a different body — so the body
    /// was changed on the way, or replayed against another notification.
    BodyMismatch,
    /// Outside the window the sender stamped on it.
    Expired,
}

/// Check a notification really came from the media server
/// (`design/09_runtime_spec.md` §6.2).
///
/// The signature travels as a JSON Web Token that carries a digest of the body
/// rather than the body itself, so both halves have to be checked: the token's
/// own signature, and that the digest matches the bytes that arrived.
/// Verifying only the token would accept a real signature stapled to a forged
/// body.
///
/// # Errors
/// Returns why it was not believed. The caller should discard the request and
/// tell the sender nothing.
pub fn verify_notification(
    authorization: &str,
    body: &[u8],
    secret: &str,
    now: i64,
) -> Result<(), NotificationRejected> {
    use NotificationRejected as Bad;

    let token = authorization
        .strip_prefix("Bearer ")
        .unwrap_or(authorization)
        .trim();
    let mut parts = token.split('.');
    let (Some(header), Some(payload), Some(signature), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return Err(Bad::Malformed);
    };

    let signing_input = format!("{header}.{payload}");
    let expected = hmac_sha256(secret.as_bytes(), signing_input.as_bytes());
    let offered = un_url64(signature).ok_or(Bad::Malformed)?;
    // Compare in constant time: a byte-by-byte comparison that stops early
    // tells an attacker how much of a guess was right.
    if !constant_time_eq(&expected, &offered) {
        return Err(Bad::BadSignature);
    }

    let claims: serde_json::Value =
        serde_json::from_slice(&un_url64(payload).ok_or(Bad::Malformed)?)
            .map_err(|_| Bad::Malformed)?;

    if let Some(exp) = claims.get("exp").and_then(serde_json::Value::as_i64) {
        if now > exp {
            return Err(Bad::Expired);
        }
    }
    if let Some(nbf) = claims.get("nbf").and_then(serde_json::Value::as_i64) {
        if now < nbf {
            return Err(Bad::Expired);
        }
    }

    let stated = claims
        .get("sha256")
        .and_then(serde_json::Value::as_str)
        .ok_or(Bad::Malformed)?;
    let actual = base64::engine::general_purpose::STANDARD.encode(Sha256::digest(body));
    if !constant_time_eq(stated.as_bytes(), actual.as_bytes()) {
        return Err(Bad::BodyMismatch);
    }
    Ok(())
}

// --- 内側の道具 ------------------------------------------------------------

fn url64(bytes: &[u8]) -> String {
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(bytes)
}

fn un_url64(text: &str) -> Option<Vec<u8>> {
    base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(text)
        .ok()
}

fn hmac_sha256(key: &[u8], message: &[u8]) -> Vec<u8> {
    // `new_from_slice` only rejects a key length no HMAC construction has.
    let mut mac = Hmac::<Sha256>::new_from_slice(key).expect("HMAC accepts any key length");
    mac.update(message);
    mac.finalize().into_bytes().to_vec()
}

fn hmac_sha1(key: &[u8], message: &[u8]) -> Vec<u8> {
    let mut mac = Hmac::<sha1::Sha1>::new_from_slice(key).expect("HMAC accepts any key length");
    mac.update(message);
    mac.finalize().into_bytes().to_vec()
}

fn constant_time_eq(left: &[u8], right: &[u8]) -> bool {
    if left.len() != right.len() {
        return false;
    }
    left.iter()
        .zip(right)
        .fold(0u8, |seen, (a, b)| seen | (a ^ b))
        == 0
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 固定資料（`tests/livekit_notification.*`）に署名した鍵。
    ///
    /// **試験のためだけの捨て鍵**であり、これが正しいことに意味があるのではなく、
    /// 「実物が送ってきた署名を、この鍵で検証できる」ことに意味がある。
    /// 実際に動かす鍵は配置ごとに作る（`deploy/media/README.md`）。
    const FIXTURE_SECRET: &str = "hg1jN8JDsecZeXuzpOYeorhDkFai8HDYzFb6rtocr3oB";

    fn request<'a>() -> JoinRequest<'a> {
        JoinRequest {
            api_key: "cobalt-dev",
            room: "MEET-ABCD1234",
            user: "USER-ABCD1234",
            display_name: "佐藤 太郎",
            permissions: RoomPermissions::participant(),
            now: 1_786_658_652,
            ttl_seconds: 4 * 3600,
        }
    }

    fn claims_of(token: &str) -> serde_json::Value {
        let payload = token.split('.').nth(1).expect("三つに分かれている");
        serde_json::from_slice(&un_url64(payload).expect("読める")).expect("JSON")
    }

    #[test]
    fn a_join_token_carries_the_user_and_the_meeting() {
        let claims = claims_of(&join_token(&request(), FIXTURE_SECRET));
        // 会議IDと利用者IDが往復することが、通知を人に結びつける唯一の手がかり。
        assert_eq!(claims["sub"], "USER-ABCD1234");
        assert_eq!(claims["video"]["room"], "MEET-ABCD1234");
        assert_eq!(claims["video"]["roomJoin"], true);
        assert_eq!(claims["iss"], "cobalt-dev");
    }

    #[test]
    fn a_join_token_expires() {
        let claims = claims_of(&join_token(&request(), FIXTURE_SECRET));
        assert_eq!(claims["nbf"], 1_786_658_652);
        assert_eq!(claims["exp"], 1_786_658_652 + 4 * 3600);
    }

    #[test]
    fn a_different_secret_makes_a_different_token() {
        let signed = join_token(&request(), FIXTURE_SECRET);
        let other = join_token(&request(), "something-else-entirely");
        // 主張は同じで署名だけが違う。
        assert_eq!(
            signed.rsplit_once('.').expect("署名がある").0,
            other.rsplit_once('.').expect("署名がある").0
        );
        assert_ne!(signed, other);
    }

    #[test]
    fn a_recorder_token_may_record_but_not_join() {
        let token = recorder_token("cobalt", FIXTURE_SECRET, 1_000, 3600);
        let claims = claims_of(&token);
        assert_eq!(claims["video"]["roomRecord"], true);
        // 参加の権利は持たない。録画のための鍵が入室にも使えては困る。
        assert!(claims["video"].get("roomJoin").is_none());
        assert_eq!(claims["exp"], 1_000 + 3600);
    }

    #[test]
    fn a_relay_credential_states_when_it_dies() {
        let credential = relay_credential("USER-ABCD1234", 1_000_000, 4 * 3600, FIXTURE_SECRET);
        assert_eq!(credential.username, "1014400:USER-ABCD1234");
        // 中継側が利用者ごとの制限を後から掛けられるよう、IDを含める。
        assert!(credential.username.ends_with(":USER-ABCD1234"));
        assert!(!credential.password.is_empty());
    }

    #[test]
    fn a_relay_password_follows_the_username() {
        let early = relay_credential("USER-A", 1_000, 60, FIXTURE_SECRET);
        let late = relay_credential("USER-A", 2_000, 60, FIXTURE_SECRET);
        // 失効時刻が変われば署名も変わる。使い回しはできない。
        assert_ne!(early.password, late.password);

        let same = relay_credential("USER-A", 1_000, 60, FIXTURE_SECRET);
        assert_eq!(early, same);
    }

    // --- 通知の検証。実物の LiveKit が送ったものを土台にする -----------------

    const REAL_AUTH: &str = include_str!("../tests/livekit_notification.auth");
    const REAL_BODY: &str = include_str!("../tests/livekit_notification.json");

    /// 通知が届いた頃合い。実物の nbf と exp の間にある。
    const WHEN_IT_ARRIVED: i64 = 1_786_661_600;

    #[test]
    fn a_real_notification_is_believed() {
        // これが通ることが、机上の実装でないことの唯一の証拠になる。
        assert_eq!(
            verify_notification(
                REAL_AUTH,
                REAL_BODY.as_bytes(),
                FIXTURE_SECRET,
                WHEN_IT_ARRIVED
            ),
            Ok(())
        );
    }

    #[test]
    fn a_notification_signed_by_someone_else_is_refused() {
        assert_eq!(
            verify_notification(
                REAL_AUTH,
                REAL_BODY.as_bytes(),
                "not-the-secret",
                WHEN_IT_ARRIVED
            ),
            Err(NotificationRejected::BadSignature)
        );
    }

    #[test]
    fn a_genuine_signature_on_a_changed_body_is_refused() {
        // 署名は本物のまま、本文だけを差し替える。本文の digest まで見なければ
        // 通ってしまう経路であり、ここが要。
        let tampered = REAL_BODY.replace("room_started", "room_finished");
        assert_ne!(tampered, REAL_BODY);
        assert_eq!(
            verify_notification(
                REAL_AUTH,
                tampered.as_bytes(),
                FIXTURE_SECRET,
                WHEN_IT_ARRIVED
            ),
            Err(NotificationRejected::BodyMismatch)
        );
    }

    #[test]
    fn a_notification_outside_its_window_is_refused() {
        let much_later = WHEN_IT_ARRIVED + 86_400;
        assert_eq!(
            verify_notification(REAL_AUTH, REAL_BODY.as_bytes(), FIXTURE_SECRET, much_later),
            Err(NotificationRejected::Expired)
        );
    }

    #[test]
    fn rubbish_is_refused_rather_than_panicking() {
        for offered in ["", "not a token", "a.b", "a.b.c.d", "....", "Bearer x.y.z"] {
            assert!(verify_notification(offered, b"{}", FIXTURE_SECRET, WHEN_IT_ARRIVED).is_err());
        }
    }

    #[test]
    fn the_bearer_prefix_is_tolerated() {
        let with_prefix = format!("Bearer {REAL_AUTH}");
        assert_eq!(
            verify_notification(
                &with_prefix,
                REAL_BODY.as_bytes(),
                FIXTURE_SECRET,
                WHEN_IT_ARRIVED
            ),
            Ok(())
        );
    }
}
