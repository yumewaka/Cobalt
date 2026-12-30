//! SSO (OIDC) ログイン（`design/screen_login.md` E-01-07〜E-01-09）.
//!
//! The authorization code flow with PKCE, done by hand against the issuer's
//! discovery document: start by sending the browser to the issuer, finish by
//! trading the code for an ID token, checking it, and finding the person it
//! names. Nobody is created here (`design/09_runtime_spec.md` §9:
//! 自動作成しない).
//!
//! Who the subject is (`design/HANDOFF.md` 2026-12-30): a link made earlier
//! by (issuer, `sub`) wins. Without one, the configured match key decides a
//! **first** binding — `email` against the user's address, `user_id` and
//! `external_id` against `preferred_username` — and the link is written so
//! the next login needs only `sub`.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use base64::Engine;
use cobalt_core::models::org::User;
use cobalt_core::models::system::{SsoMatchKey, SystemSetting};
use serde::Deserialize;
use sha2::Digest;
use tracing::{info, warn};

use crate::state::AppState;

/// How long a started login may take before its state is forgotten.
const PENDING_LIFETIME: Duration = Duration::from_secs(10 * 60);

/// Which scopes are asked for: enough to identify and to bind by address.
const SCOPES: &str = "openid email profile";

/// A login that has been sent to the issuer and not yet come back.
#[derive(Debug, Clone)]
struct Pending {
    code_verifier: String,
    nonce: String,
    next: String,
    started: Instant,
}

/// The logins in flight, keyed by `state`.
///
/// Held in the process rather than in a cookie: there is one process
/// (`design/05_non_functional.md` §9), and a state that cannot be forged or
/// replayed is simpler than one that has to be signed.
#[derive(Debug, Clone, Default)]
pub struct PendingLogins {
    held: Arc<Mutex<HashMap<String, Pending>>>,
}

impl PendingLogins {
    fn insert(&self, state: String, pending: Pending) {
        let mut held = self
            .held
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        held.retain(|_, entry| entry.started.elapsed() < PENDING_LIFETIME);
        held.insert(state, pending);
    }

    fn take(&self, state: &str) -> Option<Pending> {
        let mut held = self
            .held
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        held.remove(state)
            .filter(|entry| entry.started.elapsed() < PENDING_LIFETIME)
    }
}

/// Why a login did not end in a session.
#[derive(Debug)]
pub enum Refused {
    /// SSO is off or incompletely configured (E-01-07 should not have been offered).
    Unavailable,
    /// The flow broke: the issuer refused, the token did not check out, …
    Failed(String),
    /// The issuer vouched for someone cobalt does not know (E-01-09).
    Unregistered { identifier: String },
}

/// Who came back, and where they were going.
#[derive(Debug)]
pub struct Arrived {
    pub user: User,
    /// What to write in the login audit: the address or the subject.
    pub identifier: String,
    pub next: String,
}

/// What the issuer's discovery document says (the parts used here).
#[derive(Debug, Deserialize)]
struct Discovery {
    issuer: String,
    authorization_endpoint: String,
    token_endpoint: String,
    jwks_uri: String,
}

/// The settings that make SSO usable, read once per step.
struct Ready {
    issuer: String,
    client_id: String,
    client_secret: String,
    match_key: SsoMatchKey,
}

fn ready(state: &AppState, setting: &SystemSetting) -> Result<Ready, Refused> {
    if !setting.sso_enabled {
        return Err(Refused::Unavailable);
    }
    let issuer = setting
        .sso_issuer_url
        .as_deref()
        .map(|url| url.trim().trim_end_matches('/'))
        .filter(|url| !url.is_empty())
        .ok_or(Refused::Unavailable)?;
    let client_id = setting
        .sso_client_id
        .as_deref()
        .map(str::trim)
        .filter(|id| !id.is_empty())
        .ok_or(Refused::Unavailable)?;
    let secret = setting
        .sso_client_secret_enc
        .as_ref()
        .ok_or(Refused::Unavailable)?;
    let client_secret = state
        .cipher
        .open(secret)
        .map_err(|_| Refused::Failed("SSO の設定を読み取れません".to_string()))?;
    let match_key = setting.sso_match_key.ok_or(Refused::Unavailable)?;
    Ok(Ready {
        issuer: issuer.to_string(),
        client_id: client_id.to_string(),
        client_secret,
        match_key,
    })
}

/// Where the issuer should send the browser back to.
fn redirect_uri(origin: &str) -> String {
    format!("{}/api/sso/callback", origin.trim_end_matches('/'))
}

/// Begin a login: remember the PKCE secret and answer with the issuer's URL.
///
/// # Errors
/// [`Refused::Unavailable`] when SSO is not usable, [`Refused::Failed`] when
/// the issuer cannot be reached.
pub async fn begin(
    state: &AppState,
    origin: &str,
    next: Option<String>,
) -> Result<String, Refused> {
    let setting = state
        .db
        .system_setting()
        .await
        .map_err(|error| Refused::Failed(error.to_string()))?;
    let ready = ready(state, &setting)?;
    let discovery = discover(&ready.issuer).await?;

    let code_verifier = random_token(32);
    let code_challenge = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .encode(sha2::Sha256::digest(code_verifier.as_bytes()));
    let login_state = random_token(24);
    let nonce = random_token(24);

    let mut url = reqwest::Url::parse(&discovery.authorization_endpoint)
        .map_err(|_| Refused::Failed("発行者の認可URLが読めません".to_string()))?;
    url.query_pairs_mut()
        .append_pair("response_type", "code")
        .append_pair("client_id", &ready.client_id)
        .append_pair("redirect_uri", &redirect_uri(origin))
        .append_pair("scope", SCOPES)
        .append_pair("state", &login_state)
        .append_pair("nonce", &nonce)
        .append_pair("code_challenge", &code_challenge)
        .append_pair("code_challenge_method", "S256");

    state.sso_pending.insert(
        login_state,
        Pending {
            code_verifier,
            nonce,
            next: safe_next(next),
            started: Instant::now(),
        },
    );
    Ok(url.to_string())
}

/// Finish a login: trade the code, check the token, find the person.
///
/// # Errors
/// See [`Refused`].
pub async fn finish(
    state: &AppState,
    origin: &str,
    code: &str,
    login_state: &str,
) -> Result<Arrived, Refused> {
    let Some(pending) = state.sso_pending.take(login_state) else {
        return Err(Refused::Failed(
            "ログインの開始から時間が経ちすぎたか、手順が合っていません".to_string(),
        ));
    };
    let setting = state
        .db
        .system_setting()
        .await
        .map_err(|error| Refused::Failed(error.to_string()))?;
    let ready = ready(state, &setting)?;
    let discovery = discover(&ready.issuer).await?;

    let id_token = exchange(&discovery, &ready, origin, code, &pending.code_verifier).await?;
    let claims = verify(&discovery, &ready, &id_token).await?;
    if claims.nonce.as_deref() != Some(pending.nonce.as_str()) {
        return Err(Refused::Failed(
            "応答が開始した手順と一致しません".to_string(),
        ));
    }

    let identifier = claims.email.clone().unwrap_or_else(|| claims.sub.clone());
    let user = find_person(state, &ready, &discovery.issuer, &claims)
        .await?
        .ok_or(Refused::Unregistered {
            identifier: identifier.clone(),
        })?;
    Ok(Arrived {
        user,
        identifier,
        next: pending.next,
    })
}

/// The person the claims name, binding them on first contact.
async fn find_person(
    state: &AppState,
    ready: &Ready,
    issuer: &str,
    claims: &Claims,
) -> Result<Option<User>, Refused> {
    let db = &state.db;
    let failed = |error: cobalt_db::DbError| Refused::Failed(error.to_string());

    if let Some(link) = db
        .find_sso_link(issuer, &claims.sub)
        .await
        .map_err(failed)?
    {
        return Ok(db
            .find_user(&link.user)
            .await
            .map_err(failed)?
            .filter(|user| user.meta.is_active()));
    }

    // 初回だけ、設定の突合キーで結び付ける。
    let candidate = match ready.match_key {
        SsoMatchKey::Email => match claims.email.as_deref() {
            Some(email) if claims.email_verified != Some(false) => {
                db.find_user_by_email(email).await.map_err(failed)?
            }
            _ => None,
        },
        SsoMatchKey::UserId => match claims.preferred_username.as_deref() {
            Some(raw) => match cobalt_core::ids::UserId::parse(raw) {
                Ok(id) => db.find_user(&id).await.map_err(failed)?,
                Err(_) => None,
            },
            None => None,
        },
        SsoMatchKey::ExternalId => match claims.preferred_username.as_deref() {
            // 初回の結び付けだけなので、全員を順に見ても構わない。
            Some(raw) => {
                let mut found = None;
                for id in db.list_all_active_users().await.map_err(failed)? {
                    if let Some(user) = db.find_user(&id).await.map_err(failed)? {
                        if user.extra_info.as_deref() == Some(raw) {
                            found = Some(user);
                            break;
                        }
                    }
                }
                found
            }
            None => None,
        },
    };
    let Some(user) = candidate.filter(|user| user.meta.is_active()) else {
        return Ok(None);
    };
    // 既に別の subject と結ばれている人には、二つ目を作らない。
    if db.sso_link_of(&user.id).await.map_err(failed)?.is_some() {
        warn!(user = %user.id.as_str(), "別の SSO の識別子と結ばれている利用者に、新しい識別子が来ました");
        return Ok(None);
    }
    db.link_sso(&user.id, issuer, &claims.sub, chrono::Utc::now())
        .await
        .map_err(failed)?;
    info!(user = %user.id.as_str(), "SSO の識別子を結び付けました");
    Ok(Some(user))
}

/// What the ID token says (the parts used here).
#[derive(Debug, Deserialize)]
struct Claims {
    sub: String,
    #[serde(default)]
    nonce: Option<String>,
    #[serde(default)]
    email: Option<String>,
    #[serde(default)]
    email_verified: Option<bool>,
    #[serde(default)]
    preferred_username: Option<String>,
}

async fn discover(issuer: &str) -> Result<Discovery, Refused> {
    let url = format!("{issuer}/.well-known/openid-configuration");
    let body = http()?
        .get(&url)
        .send()
        .await
        .map_err(|error| Refused::Failed(format!("発行者に到達できません（{error}）")))?
        .error_for_status()
        .map_err(|error| Refused::Failed(format!("発行者が応答しません（{error}）")))?
        .text()
        .await
        .map_err(|error| Refused::Failed(format!("発行者の応答を読めません（{error}）")))?;
    let discovery: Discovery = serde_json::from_str(&body)
        .map_err(|_| Refused::Failed("発行者の設定情報が読めません".to_string()))?;
    if discovery.issuer.trim_end_matches('/') != issuer {
        return Err(Refused::Failed(
            "発行者の名乗りが設定と一致しません".to_string(),
        ));
    }
    Ok(discovery)
}

/// Trade the authorization code for the ID token (RFC 6749 §4.1.3, PKCE RFC 7636).
async fn exchange(
    discovery: &Discovery,
    ready: &Ready,
    origin: &str,
    code: &str,
    code_verifier: &str,
) -> Result<String, Refused> {
    #[derive(Deserialize)]
    struct TokenAnswer {
        #[serde(default)]
        id_token: Option<String>,
        #[serde(default)]
        error: Option<String>,
        #[serde(default)]
        error_description: Option<String>,
    }
    let redirect = redirect_uri(origin);
    let form = [
        ("grant_type", "authorization_code"),
        ("code", code),
        ("redirect_uri", redirect.as_str()),
        ("client_id", ready.client_id.as_str()),
        ("client_secret", ready.client_secret.as_str()),
        ("code_verifier", code_verifier),
    ];
    // application/x-www-form-urlencoded を自分で組む（reqwest の form は別機能）。
    let mut encoded = reqwest::Url::parse("http://form.invalid/")
        .map_err(|_| Refused::Failed("要求を組み立てられません".to_string()))?;
    encoded.query_pairs_mut().extend_pairs(form);
    let body = http()?
        .post(&discovery.token_endpoint)
        .header(
            reqwest::header::CONTENT_TYPE,
            "application/x-www-form-urlencoded",
        )
        .body(encoded.query().unwrap_or_default().to_string())
        .send()
        .await
        .map_err(|error| Refused::Failed(format!("トークンの要求に失敗しました（{error}）")))?
        .text()
        .await
        .map_err(|error| Refused::Failed(format!("トークンの応答を読めません（{error}）")))?;
    let answer: TokenAnswer = serde_json::from_str(&body)
        .map_err(|_| Refused::Failed("トークンの応答が読めません".to_string()))?;
    if let Some(error) = answer.error {
        // 発行者の言葉はログにだけ残す。画面には定型文（§8）。
        warn!(%error, description = answer.error_description.as_deref().unwrap_or(""), "発行者がトークンの発行を断りました");
        return Err(Refused::Failed(
            "発行者がログインを受け付けませんでした".to_string(),
        ));
    }
    answer
        .id_token
        .ok_or_else(|| Refused::Failed("ID トークンが届きませんでした".to_string()))
}

/// Check the token's signature against the issuer's published keys, and its
/// issuer, audience and expiry (OpenID Connect Core §3.1.3.7).
async fn verify(discovery: &Discovery, ready: &Ready, id_token: &str) -> Result<Claims, Refused> {
    use jsonwebtoken::{decode, decode_header, Algorithm, DecodingKey, Validation};

    #[derive(Deserialize)]
    struct Jwks {
        keys: Vec<Jwk>,
    }
    #[derive(Deserialize)]
    struct Jwk {
        #[serde(default)]
        kid: Option<String>,
        kty: String,
        #[serde(default)]
        alg: Option<String>,
        #[serde(default)]
        n: Option<String>,
        #[serde(default)]
        e: Option<String>,
        #[serde(default)]
        crv: Option<String>,
        #[serde(default)]
        x: Option<String>,
        #[serde(default)]
        y: Option<String>,
    }

    let header = decode_header(id_token)
        .map_err(|_| Refused::Failed("ID トークンの形式が読めません".to_string()))?;
    let body = http()?
        .get(&discovery.jwks_uri)
        .send()
        .await
        .map_err(|error| Refused::Failed(format!("発行者の鍵を取得できません（{error}）")))?
        .text()
        .await
        .map_err(|error| Refused::Failed(format!("発行者の鍵を読めません（{error}）")))?;
    let jwks: Jwks = serde_json::from_str(&body)
        .map_err(|_| Refused::Failed("発行者の鍵の形式が読めません".to_string()))?;
    let key = jwks
        .keys
        .iter()
        .find(|key| header.kid.is_none() || key.kid == header.kid)
        .ok_or_else(|| Refused::Failed("ID トークンに合う鍵がありません".to_string()))?;

    let unusable = || Refused::Failed("発行者の鍵を使えません".to_string());
    let decoding = match key.kty.as_str() {
        "RSA" => DecodingKey::from_rsa_components(
            key.n.as_deref().ok_or_else(unusable)?,
            key.e.as_deref().ok_or_else(unusable)?,
        )
        .map_err(|_| unusable())?,
        "EC" => DecodingKey::from_ec_components(
            key.x.as_deref().ok_or_else(unusable)?,
            key.y.as_deref().ok_or_else(unusable)?,
        )
        .map_err(|_| unusable())?,
        _ => return Err(unusable()),
    };
    let algorithm = match (header.alg, key.alg.as_deref(), key.crv.as_deref()) {
        (Algorithm::RS256, ..) => Algorithm::RS256,
        (Algorithm::RS384, ..) => Algorithm::RS384,
        (Algorithm::RS512, ..) => Algorithm::RS512,
        (Algorithm::PS256, ..) => Algorithm::PS256,
        (Algorithm::ES256, ..) => Algorithm::ES256,
        (Algorithm::ES384, ..) => Algorithm::ES384,
        _ => {
            return Err(Refused::Failed(
                "ID トークンの署名方式に対応していません".to_string(),
            ))
        }
    };
    let mut validation = Validation::new(algorithm);
    validation.set_audience(&[ready.client_id.as_str()]);
    validation.set_issuer(&[discovery.issuer.as_str()]);
    validation.set_required_spec_claims(&["exp", "iss", "aud", "sub"]);
    let data = decode::<Claims>(id_token, &decoding, &validation).map_err(|error| {
        warn!(%error, "ID トークンの検証に失敗しました");
        Refused::Failed("ID トークンを検証できませんでした".to_string())
    })?;
    Ok(data.claims)
}

fn http() -> Result<reqwest::Client, Refused> {
    reqwest::Client::builder()
        .timeout(Duration::from_secs(10))
        .build()
        .map_err(|error| Refused::Failed(format!("接続を準備できませんでした（{error}）")))
}

/// `n` random bytes as URL-safe text (RFC 7636 §4.1 for the verifier).
fn random_token(bytes: usize) -> String {
    use rand::RngCore;
    let mut buffer = vec![0u8; bytes];
    rand::thread_rng().fill_bytes(&mut buffer);
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(buffer)
}

/// Only a plain internal path may be returned to (E-01-10 の規則と同じ).
fn safe_next(next: Option<String>) -> String {
    next.filter(|path| path.starts_with('/') && !path.starts_with("//"))
        .unwrap_or_else(|| "/".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_return_path_stays_inside() {
        assert_eq!(safe_next(None), "/");
        assert_eq!(safe_next(Some("/chat".to_string())), "/chat");
        assert_eq!(safe_next(Some("//evil.example".to_string())), "/");
        assert_eq!(safe_next(Some("https://evil.example".to_string())), "/");
    }

    #[test]
    fn the_callback_sits_under_the_origin() {
        assert_eq!(
            redirect_uri("https://cobalt.example.jp/"),
            "https://cobalt.example.jp/api/sso/callback"
        );
    }

    #[test]
    fn a_pending_login_is_taken_once() {
        let pending = PendingLogins::default();
        pending.insert(
            "s1".to_string(),
            Pending {
                code_verifier: "v".to_string(),
                nonce: "n".to_string(),
                next: "/".to_string(),
                started: Instant::now(),
            },
        );
        assert!(pending.take("s1").is_some());
        assert!(pending.take("s1").is_none());
        assert!(pending.take("never").is_none());
    }

    #[test]
    fn random_tokens_are_url_safe_and_distinct() {
        let one = random_token(32);
        let two = random_token(32);
        assert_ne!(one, two);
        assert!(one
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_'));
        // 43 文字以上（RFC 7636 §4.1 の code_verifier の下限）
        assert!(one.len() >= 43);
    }
}
