//! Sending, over SMTP.
//!
//! The composed bytes are returned to the caller so the same message can be
//! appended to 送信済み — the copy kept is then byte-for-byte what went out,
//! rather than a second rendering that might differ.

use cobalt_core::models::common::MailEncryption;
use lettre::transport::smtp::authentication::Credentials as SmtpCredentials;
use lettre::transport::smtp::AsyncSmtpTransport;
use lettre::{AsyncTransport, Tokio1Executor};

use crate::compose::Outgoing;
use crate::error::{MailError, MailResult};
use crate::Credentials;

/// Send one message and return the bytes that were sent.
///
/// # Errors
/// [`MailError::Connect`], [`MailError::Authenticate`] or
/// [`MailError::Send`], kept apart so the screen can say which.
pub async fn send(credentials: Credentials<'_>, outgoing: &Outgoing) -> MailResult<Vec<u8>> {
    let message = outgoing.build()?;
    let raw = message.formatted();

    let transport = transport(&credentials)?;
    transport.send(message).await.map_err(|error| {
        if error.is_permanent() && error.to_string().contains("auth") {
            MailError::Authenticate(error.to_string())
        } else if error.is_transient() || error.is_client() {
            MailError::Connect(error.to_string())
        } else {
            MailError::Send(error.to_string())
        }
    })?;
    Ok(raw)
}

/// Confirm the outgoing server accepts the credentials, sending nothing
/// (C-13-11 接続テスト).
///
/// # Errors
/// [`MailError::Connect`] when the handshake fails.
pub async fn test(credentials: Credentials<'_>) -> MailResult<()> {
    let transport = transport(&credentials)?;
    match transport.test_connection().await {
        Ok(true) => Ok(()),
        Ok(false) => Err(MailError::Connect("接続を確立できません".into())),
        Err(error) => Err(MailError::Connect(error.to_string())),
    }
}

/// How long to wait on the outgoing server before giving up.
///
/// Long enough for a slow relay, short enough that a person is told something
/// went wrong instead of watching 「送信中」 forever.
const WAIT: std::time::Duration = std::time::Duration::from_secs(30);

/// Build the transport the encryption setting calls for.
fn transport(credentials: &Credentials<'_>) -> MailResult<AsyncSmtpTransport<Tokio1Executor>> {
    let config = credentials.config;
    let builder = match config.encryption {
        MailEncryption::None => {
            AsyncSmtpTransport::<Tokio1Executor>::builder_dangerous(&config.host)
        }
        MailEncryption::SslTls => AsyncSmtpTransport::<Tokio1Executor>::relay(&config.host)
            .map_err(|error| MailError::Connect(error.to_string()))?,
        MailEncryption::Starttls => {
            AsyncSmtpTransport::<Tokio1Executor>::starttls_relay(&config.host)
                .map_err(|error| MailError::Connect(error.to_string()))?
        }
    };

    // **返事を待ち続けない。** 暗号化の指定が口と食い違っていると（465番に
    // STARTTLS を指定した場合など）、双方が相手の第一声を待って止まる。画面は
    // 「送信中」のまま何も返らない（実機確認 2026-09-02）。
    let mut builder = builder.port(config.port).timeout(Some(WAIT));
    // A server that wants no authentication is configured with an empty user
    // name; sending empty credentials would make it refuse.
    if !config.username.is_empty() {
        builder = builder.credentials(SmtpCredentials::new(
            config.username.clone(),
            credentials.password.to_string(),
        ));
    }
    Ok(builder.build())
}
