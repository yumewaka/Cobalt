//! The mail work that both a person and the timer perform (SSR only).
//!
//! `design/09_runtime_spec.md` §7.1 describes one sync, not two. Someone
//! pressing 受信 and the five-minute timer must do the same thing — record the
//! same folders, notice the same new mail, back off the same way on failure —
//! so the sequence lives here and both callers reach it.
//!
//! The connection password is decrypted for the length of one call and never
//! held beyond it (`design/05_non_functional.md` §6.1).

use cobalt_core::ids::UserId;
use cobalt_core::models::common::MailServerConfig;
use cobalt_core::models::mail::{MailAccount, MailFolderRole};
use cobalt_db::{Db, FetchedFolder, NewMailHeader, SecretCipher, SyncOutcome};
use tracing::warn;

/// Most headers to pull from one folder in one round.
///
/// A first sync of a long-standing mailbox would otherwise fetch everything;
/// the recent tail is what the screen shows and what a new-mail notification
/// is about.
const FETCH_LIMIT: usize = 200;

/// What went wrong, in the wording the account badge shows.
#[derive(Debug, thiserror::Error)]
#[error("{0}")]
pub struct ServiceError(String);

impl ServiceError {
    fn new(message: impl Into<String>) -> Self {
        Self(message.into())
    }
}

/// The incoming server's password, in the clear for this call.
///
/// # Errors
/// [`cobalt_db::DbError`] when the record cannot be decrypted, which means the
/// key changed — the feature reports itself unavailable rather than guessing
/// (`design/05_non_functional.md` §6.1).
pub fn incoming_password(
    cipher: &SecretCipher,
    account: &MailAccount,
) -> cobalt_db::DbResult<String> {
    cipher.open(&account.incoming.password_enc)
}

/// The outgoing server's password, honouring 「受信と同じ認証情報を使う」.
///
/// # Errors
/// As [`incoming_password`].
pub fn outgoing_password(
    cipher: &SecretCipher,
    account: &MailAccount,
) -> cobalt_db::DbResult<String> {
    if account.use_incoming_auth_for_smtp {
        return incoming_password(cipher, account);
    }
    cipher.open(&account.outgoing.password_enc)
}

/// The outgoing settings as they are actually used.
///
/// 「受信と同じ資格情報を使う」 has to carry the **user name** as well as the
/// password. Moving only the password leaves the name empty, the transport
/// then offers no credentials at all, and the server refuses to relay
/// (実機確認 2026-09-02：`550 5.7.1 Relaying denied`).
pub fn outgoing_config(account: &MailAccount) -> MailServerConfig {
    let mut config = account.outgoing.clone();
    if account.use_incoming_auth_for_smtp {
        config.username = account.incoming.username.clone();
    }
    config
}

/// Fetch one account's folders and new headers, and record what came back.
///
/// A failure is written to the account rather than thrown away, because the
/// badge on the settings screen is how a person finds out their password
/// stopped working (S-13-3).
///
/// # Errors
/// [`ServiceError`] carrying the sentence the badge shows.
pub async fn sync_account(
    db: &Db,
    cipher: &SecretCipher,
    account: &MailAccount,
) -> Result<SyncOutcome, ServiceError> {
    match run_sync(db, cipher, account).await {
        Ok(outcome) => Ok(outcome),
        Err(message) => {
            let _ = db.note_sync_failure(&account.id, &message).await;
            Err(ServiceError::new(message))
        }
    }
}

/// The sequence of §7.1, with its failures turned into badge text.
async fn run_sync(
    db: &Db,
    cipher: &SecretCipher,
    account: &MailAccount,
) -> Result<SyncOutcome, String> {
    let password = incoming_password(cipher, account).map_err(|error| error.to_string())?;
    let mut session = cobalt_mail::Session::open(cobalt_mail::Credentials {
        config: &account.incoming,
        password: &password,
    })
    .await
    .map_err(|error| error.badge())?;

    let outcome = collect(db, account, &mut session).await;
    session.close().await;

    let fetched = outcome?;
    db.apply_mail_sync(account, fetched)
        .await
        .map_err(|error| error.to_string())
}

/// Walk the folders and take what is new in each.
async fn collect(
    db: &Db,
    account: &MailAccount,
    session: &mut cobalt_mail::Session,
) -> Result<Vec<FetchedFolder>, String> {
    let remote = session.folders().await.map_err(|error| error.badge())?;
    let known = db
        .mail_folders_of(&account.id)
        .await
        .map_err(|error| error.to_string())?;

    let mut fetched = Vec::new();
    for folder in remote {
        // Where to resume from: the highest identifier already recorded for
        // this folder, if it has been seen before.
        let since = match known
            .iter()
            .find(|held| held.remote_name == folder.remote_name)
        {
            Some(held) => db
                .newest_remote_uid(&held.id)
                .await
                .map_err(|error| error.to_string())?,
            None => None,
        };

        let headers = match session
            .headers_since(&folder.remote_name, since.as_deref(), FETCH_LIMIT)
            .await
        {
            Ok(headers) => headers,
            // One unreadable folder must not lose the rest of the sync: a
            // server may refuse a folder it still lists.
            Err(error) => {
                warn!(folder = %folder.remote_name, %error, "フォルダを取得できませんでした");
                Vec::new()
            }
        };

        fetched.push(FetchedFolder {
            remote_name: folder.remote_name,
            role: folder.role,
            headers: headers.into_iter().map(into_new_header).collect(),
        });
    }
    Ok(fetched)
}

/// Keep a copy of a message in the folder that plays `role`.
///
/// Absence of the folder is not a failure: not every server has a 下書き, and a
/// mail that was delivered must not be reported as failed because the copy had
/// nowhere to go.
///
/// # Errors
/// [`ServiceError`] when the server refuses the append.
pub async fn append_to_role(
    db: &Db,
    cipher: &SecretCipher,
    account: &MailAccount,
    role: MailFolderRole,
    raw: &[u8],
    seen: bool,
) -> Result<(), ServiceError> {
    let folders = db
        .mail_folders_of(&account.id)
        .await
        .map_err(|error| ServiceError::new(error.to_string()))?;
    let Some(target) = folders.into_iter().find(|folder| folder.role == role) else {
        return Ok(());
    };

    let password =
        incoming_password(cipher, account).map_err(|error| ServiceError::new(error.to_string()))?;
    let mut session = cobalt_mail::Session::open(cobalt_mail::Credentials {
        config: &account.incoming,
        password: &password,
    })
    .await
    .map_err(|error| ServiceError::new(error.badge()))?;

    let outcome = session.append(&target.remote_name, raw, seen).await;
    session.close().await;
    outcome.map_err(|error| ServiceError::new(error.to_string()))
}

/// The user an account belongs to, for the notification's recipient.
pub fn owner_of(account: &MailAccount) -> &UserId {
    &account.user
}

/// Turn a fetched summary into the record shape.
fn into_new_header(summary: cobalt_mail::HeaderSummary) -> NewMailHeader {
    NewMailHeader {
        remote_uid: summary.remote_uid,
        from_address: summary.from_address,
        from_name: summary.from_name,
        to_addresses: summary.to_addresses,
        subject: summary.subject,
        sent_at: summary.sent_at,
        has_attachment: summary.has_attachment,
        seen: summary.seen,
        size: summary.size,
    }
}
