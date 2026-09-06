//! What can go wrong talking to a mail server.
//!
//! The variants exist because `design/screen_mail.md` §3 asks the screen to
//! say something different for each: a connection failure points at the server
//! settings, an authentication failure at the password. Collapsing them into
//! one error would leave the reader guessing which to fix.

/// The result of an operation against a mail server.
pub type MailResult<T> = Result<T, MailError>;

/// Why a mail operation did not succeed.
#[derive(Debug, thiserror::Error)]
pub enum MailError {
    /// The server could not be reached: wrong host or port, no route, or TLS
    /// could not be established.
    #[error("メールサーバに接続できません。設定を確認してください")]
    Connect(String),

    /// The server was reached but refused the credentials.
    #[error("メールサーバの認証に失敗しました。パスワードを確認してください")]
    Authenticate(String),

    /// The server answered in a way the client could not follow.
    #[error("メールサーバとのやり取りに失敗しました: {0}")]
    Protocol(String),

    /// The message is no longer on the server.
    #[error("このメールはサーバ上に見つかりません")]
    NotFound,

    /// The protocol in use cannot do what was asked — POP3 and folders, for
    /// instance.
    #[error("{0}")]
    Unsupported(String),

    /// The outgoing message could not be built.
    #[error("メールを組み立てられませんでした: {0}")]
    Compose(String),

    /// The message was built but the server would not take it.
    #[error("メールを送信できませんでした")]
    Send(String),
}

impl MailError {
    /// The sentence to record in `MailAccount.last_error`, which the account
    /// list shows as a badge (S-13-3).
    ///
    /// Deliberately the display text and nothing more: the underlying detail
    /// may quote a server response, and that is for the log, not for a field
    /// that is read back to the screen.
    pub fn badge(&self) -> String {
        self.to_string()
    }

    /// Whether this is the failure that should stop the periodic fetch from
    /// retrying at full speed (`design/09_runtime_spec.md` §7.1).
    ///
    /// A rejected password will be rejected again a minute later; a refused
    /// connection may simply be a server that is briefly down.
    pub fn is_authentication(&self) -> bool {
        matches!(self, Self::Authenticate(_))
    }
}
