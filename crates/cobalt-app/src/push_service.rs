//! ブラウザプッシュの送出（`design/08_notification.md` §4.3）.
//!
//! Web Push as the browsers speak it: the payload is encrypted to the
//! subscription's key with `aes128gcm` (RFC 8291) and the request is signed
//! with the instance's VAPID key (RFC 8292). Written against the crates the
//! tree already carries (`p256`, `hkdf`, `aes-gcm`) rather than the
//! `web-push` crate, whose encryption backend needs OpenSSL — which this
//! Windows build does not have and the deployment image does not need
//! (`design/HANDOFF.md` 2026-12-30).
//!
//! The VAPID key pair is the instance's: made once at startup when absent
//! (`ensure_keys`), kept sealed in `push_keys_enc`, and replaced only on
//! purpose (`regenerate`), which also forgets every subscription — they were
//! made for the old key.

use std::time::Duration;

use aes_gcm::aead::{Aead, KeyInit};
use aes_gcm::Aes128Gcm;
use base64::engine::general_purpose::URL_SAFE_NO_PAD as B64;
use base64::Engine;
use cobalt_core::ids::PushSubscriptionId;
use cobalt_core::models::common::ActorRef;
use cobalt_core::models::notification::{Notification, PushSubscription};
use cobalt_db::{Db, SecretCipher};
use hkdf::Hkdf;
use p256::ecdsa::signature::Signer;
use p256::ecdsa::{Signature, SigningKey};
use p256::elliptic_curve::sec1::ToEncodedPoint;
use p256::{PublicKey, SecretKey};
use serde::{Deserialize, Serialize};
use sha2::Sha256;
use tracing::{info, warn};

/// How many consecutive failures retire a subscription (§4.3 — 一定回数).
const FAILURES_BEFORE_REMOVAL: u32 = 5;

/// How long a push service may hold a message for an offline browser.
const TTL_SECONDS: u32 = 86_400;

/// How long a VAPID token stays valid (the maximum RFC 8292 allows is 24h).
const TOKEN_LIFETIME_SECONDS: i64 = 12 * 60 * 60;

/// Record size written into the `aes128gcm` header. One record carries the
/// whole payload; the size only has to be at least that.
const RECORD_SIZE: u32 = 4096;

/// The instance's VAPID key pair, as stored (sealed) in the settings.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VapidKeys {
    /// Uncompressed P-256 point, base64url — what the browser is given as
    /// `applicationServerKey`.
    pub public: String,
    /// 32-byte scalar, base64url.
    pub private: String,
}

impl VapidKeys {
    /// A fresh pair from the OS random source.
    #[must_use]
    pub fn generate() -> Self {
        let secret = SecretKey::random(&mut rand::rngs::OsRng);
        Self::from_secret(&secret)
    }

    fn from_secret(secret: &SecretKey) -> Self {
        Self {
            public: B64.encode(secret.public_key().to_encoded_point(false).as_bytes()),
            private: B64.encode(secret.to_bytes()),
        }
    }

    fn secret(&self) -> Result<SecretKey, String> {
        let bytes = decode(&self.private)?;
        SecretKey::from_slice(&bytes).map_err(|_| "プッシュ配信の秘密鍵が読めません".to_string())
    }
}

/// What a browser hands over when it subscribes, as stored (sealed) on the
/// subscription.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SubscriptionKeys {
    pub p256dh: String,
    pub auth: String,
}

/// Make sure the instance has a key pair. Returns whether one was made now.
///
/// # Errors
/// The settings could not be read or written.
pub async fn ensure_keys(db: &Db, cipher: &SecretCipher) -> Result<bool, String> {
    let setting = db
        .system_setting()
        .await
        .map_err(|error| error.to_string())?;
    if setting.push_keys_enc.is_some() {
        return Ok(false);
    }
    store_new_keys(db, cipher, ActorRef::System).await?;
    Ok(true)
}

/// Replace the key pair and forget every subscription made for the old one.
///
/// # Errors
/// The settings or the subscriptions could not be written.
pub async fn regenerate(db: &Db, cipher: &SecretCipher, actor: ActorRef) -> Result<String, String> {
    let keys = store_new_keys(db, cipher, actor).await?;
    db.delete_all_push_subscriptions()
        .await
        .map_err(|error| error.to_string())?;
    info!("プッシュ配信の鍵を再生成し、登録済みの端末をすべて外しました");
    Ok(keys.public)
}

async fn store_new_keys(
    db: &Db,
    cipher: &SecretCipher,
    actor: ActorRef,
) -> Result<VapidKeys, String> {
    let keys = VapidKeys::generate();
    let json = serde_json::to_string(&keys).map_err(|error| error.to_string())?;
    let sealed = cipher.seal(&json).map_err(|error| error.to_string())?;
    db.update_system_setting(actor, |setting| setting.push_keys_enc = Some(sealed))
        .await
        .map_err(|error| error.to_string())?;
    Ok(keys)
}

/// The public key browsers subscribe with, if the instance has one.
pub async fn public_key(db: &Db, cipher: &SecretCipher) -> Option<String> {
    let setting = db.system_setting().await.ok()?;
    let keys = open_keys(cipher, setting.push_keys_enc.as_ref()?)?;
    Some(keys.public)
}

fn open_keys(
    cipher: &SecretCipher,
    sealed: &cobalt_core::models::common::EncryptedSecret,
) -> Option<VapidKeys> {
    let json = cipher.open(sealed).ok()?;
    serde_json::from_str(&json).ok()
}

/// Seal what a browser handed over, for storing on the subscription.
///
/// # Errors
/// The keys are not base64url, or the cipher refuses.
pub fn seal_subscription_keys(
    cipher: &SecretCipher,
    p256dh: &str,
    auth: &str,
) -> Result<cobalt_core::models::common::EncryptedSecret, String> {
    let point = decode(p256dh)?;
    if PublicKey::from_sec1_bytes(&point).is_err() {
        return Err("ブラウザの鍵の形式が正しくありません".to_string());
    }
    if decode(auth)?.len() != 16 {
        return Err("ブラウザの認証鍵の長さが正しくありません".to_string());
    }
    let json = serde_json::to_string(&SubscriptionKeys {
        p256dh: p256dh.to_string(),
        auth: auth.to_string(),
    })
    .map_err(|error| error.to_string())?;
    cipher.seal(&json).map_err(|error| error.to_string())
}

/// Push one notification to every browser the recipient registered.
///
/// Returns whether at least one accepted it. Failures are handled per
/// subscription: a gone endpoint is removed at once, anything else counts
/// against it until [`FAILURES_BEFORE_REMOVAL`].
pub async fn send_all(
    db: &Db,
    cipher: &SecretCipher,
    notification: &Notification,
    route: &str,
) -> bool {
    let Ok(setting) = db.system_setting().await else {
        return false;
    };
    let Some(keys) = setting
        .push_keys_enc
        .as_ref()
        .and_then(|sealed| open_keys(cipher, sealed))
    else {
        return false;
    };
    let subscriptions = db
        .push_subscriptions(&notification.recipient)
        .await
        .unwrap_or_default();
    if subscriptions.is_empty() {
        return false;
    }
    // 中身は要約だけ（§4.2 と同じ線）。画面はクリックで開く。
    let payload = serde_json::json!({
        "title": "cobalt",
        "body": notification.summary,
        "path": route,
        "tag": notification.id.as_str(),
    })
    .to_string();
    let subject = setting
        .smtp_from_address
        .as_deref()
        .map(|address| format!("mailto:{address}"))
        .unwrap_or_else(|| "mailto:cobalt@localhost".to_string());
    let Ok(client) = reqwest::Client::builder()
        .timeout(Duration::from_secs(10))
        .build()
    else {
        return false;
    };

    let mut delivered = false;
    for subscription in subscriptions {
        match send_one(
            &client,
            cipher,
            &keys,
            &subject,
            &subscription,
            payload.as_bytes(),
        )
        .await
        {
            Ok(()) => {
                delivered = true;
                let _ = db.touch_push_subscription(&subscription.id).await;
            }
            Err(Failure::Gone) => {
                info!(subscription = %subscription.id.as_str(), "配信先が無くなっていたので購読を外しました");
                let _ = db.delete_push_subscription(&subscription.id).await;
            }
            Err(Failure::Other(reason)) => {
                warn!(subscription = %subscription.id.as_str(), %reason, "プッシュを配信できませんでした");
                retire_if_hopeless(db, &subscription.id).await;
            }
        }
    }
    delivered
}

async fn retire_if_hopeless(db: &Db, id: &PushSubscriptionId) {
    match db.note_push_failure(id).await {
        Ok(failures) if failures >= FAILURES_BEFORE_REMOVAL => {
            info!(subscription = %id.as_str(), failures, "失敗が続いたので購読を外しました");
            let _ = db.delete_push_subscription(id).await;
        }
        Ok(_) => {}
        Err(error) => warn!(%error, "購読の失敗回数を記録できませんでした"),
    }
}

/// Why one delivery did not happen.
enum Failure {
    /// 404／410 — the browser unsubscribed or the service forgot it.
    Gone,
    Other(String),
}

async fn send_one(
    client: &reqwest::Client,
    cipher: &SecretCipher,
    keys: &VapidKeys,
    subject: &str,
    subscription: &PushSubscription,
    payload: &[u8],
) -> Result<(), Failure> {
    let other = |reason: String| Failure::Other(reason);
    let json = cipher
        .open(&subscription.keys_enc)
        .map_err(|error| other(error.to_string()))?;
    let browser: SubscriptionKeys =
        serde_json::from_str(&json).map_err(|_| other("購読の鍵が読めません".to_string()))?;
    let ua_public = decode(&browser.p256dh).map_err(other)?;
    let auth = decode(&browser.auth).map_err(other)?;

    let mut salt = [0_u8; 16];
    rand::RngCore::fill_bytes(&mut rand::rngs::OsRng, &mut salt);
    let ephemeral = SecretKey::random(&mut rand::rngs::OsRng);
    let body = encrypt_record(&ua_public, &auth, &ephemeral, &salt, payload).map_err(other)?;

    let audience = endpoint_origin(&subscription.endpoint)
        .ok_or_else(|| other("配信先の URL が読めません".to_string()))?;
    let authorization =
        vapid_header(keys, &audience, subject, chrono::Utc::now().timestamp()).map_err(other)?;

    let response = client
        .post(&subscription.endpoint)
        .header("TTL", TTL_SECONDS.to_string())
        .header("Urgency", "normal")
        .header(reqwest::header::CONTENT_ENCODING, "aes128gcm")
        .header(reqwest::header::CONTENT_TYPE, "application/octet-stream")
        .header(reqwest::header::AUTHORIZATION, authorization)
        .body(body)
        .send()
        .await
        .map_err(|error| other(format!("配信先に到達できません（{error}）")))?;
    match response.status().as_u16() {
        200..=202 => Ok(()),
        404 | 410 => Err(Failure::Gone),
        status => {
            let detail = response.text().await.unwrap_or_default();
            Err(other(format!(
                "HTTP {status} {}",
                detail.chars().take(120).collect::<String>()
            )))
        }
    }
}

/// `scheme://host[:port]` of the push service, which is what VAPID's `aud` names.
fn endpoint_origin(endpoint: &str) -> Option<String> {
    let url = reqwest::Url::parse(endpoint).ok()?;
    let origin = url.origin();
    origin.is_tuple().then(|| origin.ascii_serialization())
}

/// Encrypt `plaintext` for the browser (RFC 8291 §3, `aes128gcm` of RFC 8188).
///
/// Deterministic given the salt and the sender's key, which is what lets the
/// RFC's own example be a test.
///
/// # Errors
/// Keys that do not parse, or the cipher refusing.
pub(crate) fn encrypt_record(
    ua_public: &[u8],
    auth: &[u8],
    as_secret: &SecretKey,
    salt: &[u8; 16],
    plaintext: &[u8],
) -> Result<Vec<u8>, String> {
    let ua_key = PublicKey::from_sec1_bytes(ua_public)
        .map_err(|_| "ブラウザの鍵の形式が正しくありません".to_string())?;
    let ua_point = ua_key.to_encoded_point(false);
    let as_point = as_secret.public_key().to_encoded_point(false);
    let shared = p256::ecdh::diffie_hellman(as_secret.to_nonzero_scalar(), ua_key.as_affine());

    // IKM = HKDF(auth, ecdh_secret, "WebPush: info" || 0x00 || ua_public || as_public, 32)
    let mut key_info = Vec::with_capacity(14 + 65 + 65);
    key_info.extend_from_slice(b"WebPush: info\0");
    key_info.extend_from_slice(ua_point.as_bytes());
    key_info.extend_from_slice(as_point.as_bytes());
    let mut ikm = [0_u8; 32];
    Hkdf::<Sha256>::new(Some(auth), shared.raw_secret_bytes())
        .expand(&key_info, &mut ikm)
        .map_err(|_| "鍵の導出に失敗しました".to_string())?;

    // CEK and nonce (RFC 8188 §2.2 / RFC 8291 §3.4)
    let prk = Hkdf::<Sha256>::new(Some(salt), &ikm);
    let mut cek = [0_u8; 16];
    prk.expand(b"Content-Encoding: aes128gcm\0", &mut cek)
        .map_err(|_| "鍵の導出に失敗しました".to_string())?;
    let mut nonce = [0_u8; 12];
    prk.expand(b"Content-Encoding: nonce\0", &mut nonce)
        .map_err(|_| "鍵の導出に失敗しました".to_string())?;

    // One record, padded with the final-record delimiter.
    let mut record = Vec::with_capacity(plaintext.len() + 1);
    record.extend_from_slice(plaintext);
    record.push(0x02);
    let cipher = Aes128Gcm::new_from_slice(&cek).map_err(|_| "暗号を準備できません".to_string())?;
    let sealed = cipher
        .encrypt(
            &aes_gcm::Nonce::<aes_gcm::aes::cipher::consts::U12>::from(nonce),
            record.as_ref(),
        )
        .map_err(|_| "暗号化に失敗しました".to_string())?;

    // Header: salt(16) | rs(4) | idlen(1) | keyid(65) — then the record.
    let mut body = Vec::with_capacity(16 + 4 + 1 + 65 + sealed.len());
    body.extend_from_slice(salt);
    body.extend_from_slice(&RECORD_SIZE.to_be_bytes());
    body.push(65);
    body.extend_from_slice(as_point.as_bytes());
    body.extend_from_slice(&sealed);
    Ok(body)
}

/// The `Authorization` value for one push service (RFC 8292 §2 and §3).
fn vapid_header(
    keys: &VapidKeys,
    audience: &str,
    subject: &str,
    now: i64,
) -> Result<String, String> {
    let header = B64.encode(br#"{"typ":"JWT","alg":"ES256"}"#);
    let claims = B64.encode(
        serde_json::json!({
            "aud": audience,
            "exp": now + TOKEN_LIFETIME_SECONDS,
            "sub": subject,
        })
        .to_string(),
    );
    let signing_input = format!("{header}.{claims}");
    let signing = SigningKey::from(keys.secret()?);
    let signature: Signature = signing.sign(signing_input.as_bytes());
    let token = format!("{signing_input}.{}", B64.encode(signature.to_bytes()));
    Ok(format!("vapid t={token}, k={}", keys.public))
}

/// base64url with or without padding — browsers differ.
fn decode(text: &str) -> Result<Vec<u8>, String> {
    B64.decode(text.trim().trim_end_matches('='))
        .map_err(|_| "鍵の文字列が base64url ではありません".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// RFC 8291 Appendix A: the one encryption the whole Web Push world agrees on.
    #[test]
    fn the_rfc_example_encrypts_to_the_rfc_ciphertext() {
        let ua_public = decode("BCVxsr7N_eNgVRqvHtD0zTZsEc6-VV-JvLexhqUzORcxaOzi6-AYWXvTBHm4bjyPjs7Vd8pZGH6SRpkNtoIAiw4").unwrap();
        let auth = decode("BTBZMqHH6r4Tts7J_aSIgg").unwrap();
        let as_secret =
            SecretKey::from_slice(&decode("yfWPiYE-n46HLnH0KqZOF1fJJU3MYrct3AELtAQ-oRw").unwrap())
                .unwrap();
        let salt: [u8; 16] = decode("DGv6ra1nlYgDCS1FRnbzlw")
            .unwrap()
            .try_into()
            .unwrap();
        let body = encrypt_record(
            &ua_public,
            &auth,
            &as_secret,
            &salt,
            b"When I grow up, I want to be a watermelon",
        )
        .unwrap();
        assert_eq!(
            B64.encode(&body),
            "DGv6ra1nlYgDCS1FRnbzlwAAEABBBP4z9KsN6nGRTbVYI_c7VJSPQTBtkgcy27mlmlMoZIIgDll6e3vCYLocInmYWAmS6TlzAC8wEqKK6PBru3jl7A_yl95bQpu6cVPTpK4Mqgkf1CXztLVBSt2Ks3oZwbuwXPXLWyouBWLVWGNWQexSgSxsj_Qulcy4a-fN"
        );
    }

    #[test]
    fn generated_keys_round_trip_and_sign() {
        let keys = VapidKeys::generate();
        assert_eq!(decode(&keys.public).unwrap().len(), 65);
        assert_eq!(decode(&keys.private).unwrap().len(), 32);
        let header = vapid_header(
            &keys,
            "https://push.example",
            "mailto:x@example.jp",
            1_700_000_000,
        )
        .unwrap();
        assert!(header.starts_with("vapid t="));
        assert!(header.contains(&format!(", k={}", keys.public)));
        // JWT は 3 つの部分
        let token = header
            .trim_start_matches("vapid t=")
            .split(',')
            .next()
            .unwrap();
        assert_eq!(token.split('.').count(), 3);
    }

    #[test]
    fn the_audience_is_the_origin_of_the_endpoint() {
        assert_eq!(
            endpoint_origin("https://fcm.googleapis.com/fcm/send/abc:def").as_deref(),
            Some("https://fcm.googleapis.com")
        );
        assert_eq!(
            endpoint_origin("https://wns2-bl2p.notify.windows.com:443/w/?token=x").as_deref(),
            Some("https://wns2-bl2p.notify.windows.com")
        );
        assert!(endpoint_origin("not a url").is_none());
    }

    #[test]
    fn base64url_tolerates_padding() {
        assert_eq!(decode("BTBZMqHH6r4Tts7J_aSIgg==").unwrap().len(), 16);
        assert!(decode("not*base64").is_err());
    }
}
