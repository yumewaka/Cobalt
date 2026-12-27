//! `cobalt-mail` — talking to the mail servers a user has configured (F-09).
//!
//! Server-only, and deliberately the only place that speaks IMAP, POP3 or
//! SMTP. Everything above it works in the terms of
//! `design/07_data_model.md` §6 and never sees a protocol response.
//!
//! cobalt keeps **headers only** (§6.3): the list is drawn from what was
//! fetched, while a body or an attachment is pulled from the server at the
//! moment it is opened and is not written down. That decision shapes this
//! crate — [`Session::headers_since`] is cheap and runs on a timer, while
//! [`Session::fetch_message`] is the expensive call made once per reading.
//!
//! Nothing here logs a body, an attachment or a password
//! (`design/05_non_functional.md` §8).

mod compose;
mod error;
mod imap;
mod message;
mod outbox;
mod pop3;
mod render;
mod smtp;

pub use compose::{Outgoing, OutgoingAttachment};
pub use error::{MailError, MailResult};
pub use message::{FetchedAttachment, FetchedMessage, HeaderSummary, RemoteFolder};
pub use outbox::{Outbox, StagedAttachment};
pub use render::{html_body, text_body, SafeBody};

use cobalt_core::models::common::{MailProtocol, MailServerConfig};
use cobalt_core::models::mail::MailFolderRole;

/// What a connection needs: the server settings plus the password in the
/// clear, decrypted by the caller for the length of the call only.
pub struct Credentials<'a> {
    pub config: &'a MailServerConfig,
    pub password: &'a str,
}

/// An open conversation with one incoming mail server.
///
/// The two protocols differ in what they can do, and the difference is real
/// rather than hidden: POP3 has no folders and no server-side flags, so the
/// operations that need them report [`MailError::Unsupported`] instead of
/// pretending to have worked.
pub enum Session {
    Imap(Box<imap::ImapSession>),
    Pop3(Box<pop3::Pop3Session>),
}

impl Session {
    /// Connect and authenticate.
    ///
    /// # Errors
    /// [`MailError::Connect`] when the server cannot be reached,
    /// [`MailError::Authenticate`] when it refuses the credentials — the two
    /// are kept apart because the screen says something different for each
    /// (`design/screen_mail.md` §3).
    pub async fn open(credentials: Credentials<'_>) -> MailResult<Self> {
        match credentials.config.protocol {
            MailProtocol::Imap => Ok(Self::Imap(Box::new(
                imap::ImapSession::open(credentials).await?,
            ))),
            MailProtocol::Pop3 => Ok(Self::Pop3(Box::new(
                pop3::Pop3Session::open(credentials).await?,
            ))),
            // An outgoing server is not something to receive from.
            MailProtocol::Smtp => Err(MailError::Unsupported(
                "受信の方式として SMTP は使えません".into(),
            )),
        }
    }

    /// The folders the server offers.
    ///
    /// POP3 has exactly one, which is reported as the inbox so the screen has
    /// something coherent to draw.
    ///
    /// # Errors
    /// [`MailError::Protocol`] when the server answers unexpectedly.
    pub async fn folders(&mut self) -> MailResult<Vec<RemoteFolder>> {
        match self {
            Self::Imap(session) => session.folders().await,
            Self::Pop3(_) => Ok(vec![RemoteFolder {
                remote_name: "INBOX".to_string(),
                role: MailFolderRole::Inbox,
            }]),
        }
    }

    /// The headers in `folder` newer than the highest identifier already held.
    ///
    /// Passing `None` asks for the most recent page, which is what a first
    /// sync does.
    ///
    /// # Errors
    /// [`MailError::Protocol`] when the server answers unexpectedly.
    pub async fn headers_since(
        &mut self,
        folder: &str,
        since_uid: Option<&str>,
        limit: usize,
    ) -> MailResult<Vec<HeaderSummary>> {
        match self {
            Self::Imap(session) => session.headers_since(folder, since_uid, limit).await,
            Self::Pop3(session) => session.headers_since(since_uid, limit).await,
        }
    }

    /// One whole message, body and attachments included.
    ///
    /// # Errors
    /// [`MailError::NotFound`] when the identifier no longer exists on the
    /// server, which happens when it was moved or deleted elsewhere.
    pub async fn fetch_message(&mut self, folder: &str, uid: &str) -> MailResult<FetchedMessage> {
        match self {
            Self::Imap(session) => session.fetch_message(folder, uid).await,
            Self::Pop3(session) => session.fetch_message(uid).await,
        }
    }

    /// Mark a message read or unread on the server.
    ///
    /// # Errors
    /// [`MailError::Unsupported`] on POP3, which has no server-side flags.
    pub async fn set_seen(&mut self, folder: &str, uid: &str, seen: bool) -> MailResult<()> {
        match self {
            Self::Imap(session) => session.set_seen(folder, uid, seen).await,
            Self::Pop3(_) => Err(MailError::Unsupported(
                "POP3 では既読の状態をサーバに残せません".into(),
            )),
        }
    }

    /// Move a message to another folder (E-08-16, 削除).
    ///
    /// # Errors
    /// [`MailError::Unsupported`] on POP3, which has no folders to move
    /// between.
    pub async fn move_message(&mut self, from: &str, uid: &str, to: &str) -> MailResult<()> {
        match self {
            Self::Imap(session) => session.move_message(from, uid, to).await,
            Self::Pop3(_) => Err(MailError::Unsupported(
                "POP3 ではメールを移動できません".into(),
            )),
        }
    }

    /// Delete a message outright — 「完全に削除」 from the trash.
    ///
    /// # Errors
    /// [`MailError::Protocol`] when the server refuses.
    pub async fn delete_message(&mut self, folder: &str, uid: &str) -> MailResult<()> {
        match self {
            Self::Imap(session) => session.delete_message(folder, uid).await,
            Self::Pop3(session) => session.delete_message(uid).await,
        }
    }

    /// Put a message into a folder: a sent copy, or a draft.
    ///
    /// # Errors
    /// [`MailError::Unsupported`] on POP3.
    pub async fn append(&mut self, folder: &str, raw: &[u8], seen: bool) -> MailResult<()> {
        match self {
            Self::Imap(session) => session.append(folder, raw, seen).await,
            Self::Pop3(_) => Err(MailError::Unsupported(
                "POP3 ではサーバ上に保存できません".into(),
            )),
        }
    }

    /// Close the conversation politely.
    ///
    /// A failure here is not worth reporting: the work is already done and the
    /// socket will be dropped either way.
    pub async fn close(self) {
        match self {
            Self::Imap(session) => session.close().await,
            Self::Pop3(session) => session.close().await,
        }
    }
}

/// Send one message and, when the account has a place for it, keep a copy.
///
/// # Errors
/// [`MailError::Connect`] or [`MailError::Authenticate`] against the outgoing
/// server, [`MailError::Compose`] when the message cannot be built.
pub async fn send(credentials: Credentials<'_>, outgoing: &Outgoing) -> MailResult<Vec<u8>> {
    smtp::send(credentials, outgoing).await
}

/// Check that a server is reachable and the credentials are accepted, without
/// changing anything (C-13-11 接続テスト).
///
/// # Errors
/// The same distinctions as [`Session::open`], so the screen can say which of
/// the two went wrong.
pub async fn test_incoming(credentials: Credentials<'_>) -> MailResult<()> {
    let mut session = Session::open(credentials).await?;
    let outcome = session.folders().await.map(|_| ());
    session.close().await;
    outcome
}

/// The same check for the outgoing server.
///
/// # Errors
/// As [`send`], minus the composition step.
pub async fn test_outgoing(credentials: Credentials<'_>) -> MailResult<()> {
    smtp::test(credentials).await
}
