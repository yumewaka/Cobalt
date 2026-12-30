//! The connection tests of S-14 (SSR only).
//!
//! `design/screen_settings.md` §3 asks that a failure be told apart:
//! 到達不可・認証失敗・証明書エラー are three different things for whoever is
//! filling the form in, and lumping them into 「失敗しました」 turns a
//! two-minute fix into an afternoon. So each probe returns a sentence naming
//! which of them happened.
//!
//! None of these write anything. A test is something one runs repeatedly while
//! getting a setting right.

use cobalt_core::models::common::MailServerConfig;

/// Send a test message through the configured SMTP server (E-14-10).
///
/// # Errors
/// A sentence for the screen, already distinguishing the three failures.
pub async fn send_test_mail(
    smtp: &MailServerConfig,
    password: &str,
    from: &str,
    to: &str,
) -> Result<(), String> {
    let outgoing = cobalt_mail::Outgoing {
        from_name: "cobalt".to_string(),
        from_address: from.to_string(),
        to: vec![to.to_string()],
        subject: "cobalt のテストメール".to_string(),
        body: "このメッセージは cobalt のシステム設定（S-14-3）から送信されました。\n\
               これが届いていれば、通知メールの送信設定は正しく動いています。"
            .to_string(),
        ..cobalt_mail::Outgoing::default()
    };

    cobalt_mail::send(
        cobalt_mail::Credentials {
            config: smtp,
            password,
        },
        &outgoing,
    )
    .await
    .map(|_| ())
    .map_err(describe_mail_failure)
}

/// Turn a mail failure into the sentence §3 asks for.
fn describe_mail_failure(error: cobalt_mail::MailError) -> String {
    use cobalt_mail::MailError;
    match error {
        MailError::Authenticate(detail) => format!("認証に失敗しました（{detail}）"),
        MailError::Connect(detail) => {
            // lettre は証明書の不一致も接続の失敗として運ぶので、
            // ここで読み分ける。運用者が直す先が違う。
            if looks_like_certificate_trouble(&detail) {
                format!("証明書を確認できませんでした（{detail}）")
            } else {
                format!("サーバに到達できませんでした（{detail}）")
            }
        }
        other => format!("送信できませんでした（{other}）"),
    }
}

/// Whether a connection failure was really about TLS.
fn looks_like_certificate_trouble(detail: &str) -> bool {
    let lowered = detail.to_ascii_lowercase();
    ["certificate", "tls", "ssl", "handshake", "self-signed"]
        .iter()
        .any(|mark| lowered.contains(mark))
}

/// Fetch the issuer's OpenID configuration (E-14-05).
///
/// Reaching the discovery document is the honest test: it proves the address
/// is right, that TLS works, and that what answers is actually an OIDC
/// provider — none of which a plain connection would show.
///
/// # Errors
/// A sentence for the screen.
pub async fn probe_issuer(issuer: &str) -> Result<(), String> {
    let issuer = issuer.trim().trim_end_matches('/');
    if issuer.is_empty() {
        return Err("発行者URLを入力してください".to_string());
    }
    if !cobalt_core::settings::issuer_scheme_allowed(issuer) {
        return Err(cobalt_core::messages::SSO_ISSUER_SCHEME.to_string());
    }
    let document = format!("{issuer}/.well-known/openid-configuration");

    let answer = fetch(&document).await?;
    if !answer.ok {
        return Err(format!(
            "発行者の情報を取得できませんでした（HTTP {}）",
            answer.status
        ));
    }
    // 中身まで見て、OIDC の発行者であることを確かめる。
    if !answer.body.contains("authorization_endpoint") {
        return Err("応答が OpenID Connect の設定情報ではありません".to_string());
    }
    Ok(())
}

/// Reach the media server (E-14-13).
///
/// # Errors
/// A sentence for the screen.
pub async fn probe_url(url: &str) -> Result<(), String> {
    let url = url.trim();
    if url.is_empty() {
        return Err("接続先を入力してください".to_string());
    }
    if !(url.starts_with("https://") || url.starts_with("http://")) {
        return Err("接続先は http:// または https:// で始まる必要があります".to_string());
    }
    let answer = fetch(url).await?;
    // 4xx でも「何かが応答している」ことは分かる。会議サーバの入口が
    // 認証を要求するのは普通なので、到達できた事実を成功として扱う。
    if answer.status >= 500 {
        return Err(format!(
            "接続先が応答しませんでした（HTTP {}）",
            answer.status
        ));
    }
    Ok(())
}

/// What a probe got back.
struct Answer {
    ok: bool,
    status: u16,
    body: String,
}

/// One GET, with the failures separated as §3 requires.
async fn fetch(url: &str) -> Result<Answer, String> {
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(10))
        .build()
        .map_err(|error| format!("接続を準備できませんでした（{error}）"))?;

    match client.get(url).send().await {
        Ok(response) => {
            let status = response.status();
            let body = response.text().await.unwrap_or_default();
            Ok(Answer {
                ok: status.is_success(),
                status: status.as_u16(),
                body,
            })
        }
        Err(error) => Err(describe_http_failure(&error)),
    }
}

/// Name which of the three went wrong.
fn describe_http_failure(error: &reqwest::Error) -> String {
    if error.is_timeout() {
        return "接続がタイムアウトしました".to_string();
    }
    let detail = error.to_string();
    if looks_like_certificate_trouble(&detail) {
        return format!("証明書を確認できませんでした（{detail}）");
    }
    if error.is_connect() {
        return format!("サーバに到達できませんでした（{detail}）");
    }
    format!("接続できませんでした（{detail}）")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tls_trouble_is_told_apart_from_being_unreachable() {
        assert!(looks_like_certificate_trouble(
            "invalid peer certificate: UnknownIssuer"
        ));
        assert!(looks_like_certificate_trouble("TLS handshake failed"));
        assert!(!looks_like_certificate_trouble(
            "connection refused (os error 111)"
        ));
    }

    #[tokio::test]
    async fn an_issuer_without_https_is_refused_before_any_request() {
        let refusal = probe_issuer("http://sso.example.jp").await.unwrap_err();
        assert!(refusal.contains("https"), "{refusal}");
    }

    #[tokio::test]
    async fn an_empty_issuer_asks_for_one() {
        assert!(probe_issuer("   ").await.is_err());
        assert!(probe_url("").await.is_err());
    }

    #[tokio::test]
    async fn a_media_server_needs_a_scheme() {
        let refusal = probe_url("media.example.jp:7880").await.unwrap_err();
        assert!(refusal.contains("http"), "{refusal}");
    }
}
